//! Offset Face made from the wall a shell builds, where the kernel's own face move is refused.
//!
//! The kernel moves faces one beside the other and needs to know how far each surface has to be
//! continued to meet the next. Two fitted surfaces that run smoothly into each other (the flat side
//! and the round end of a slot swept with a twist) give it no such bound: there is no crossing to
//! find (#14377). A shell offsets such faces together and does build them. The wall between a face
//! and its offset is all that the move adds or takes away, so the moved body is the old one with
//! that wall or without it.

use crate::body::{SurfaceKind, surface_kind};
use crate::history::FaceOrigin;
use crate::{Body, BoolOp, Result};
use solidcraft_smlib::Brep;
use solidcraft_smlib::history::Order;

/// How far the volume may be off, as a share of the wall's: the measured volumes of fitted faces.
const WALL_SHARE: f64 = 1e-6;

/// `body` with `faces` moved by `along`, from a wall on them. `sb` is the SMLib form `body` keeps
/// and `order` its numbering. Where every face is picked the wall closes round the body or follows it
/// inside. That cut can leave an edge in pieces: the flat faces are then cut back after the others.
/// `None` where no two fitted picks share an edge, for a body of several solids or with a hollow in
/// it, and where the wall or the body with it cannot be made.
///
/// # Errors
/// A stop.
pub(crate) fn moved(body: &Body, sb: &Brep, order: Option<&Order>, faces: &[usize], along: f64) -> Result<Option<Body>> {
    use crate::swept_face::unless_stopped;
    let fitted = |f: &usize| body.record().faces.get(*f).is_some_and(|face| surface_kind(&face.surface) == SurfaceKind::Freeform);
    let run_on = |on: &[u32]| {
        let [a, b] = on else { return false };
        a != b && [a, b].iter().all(|&&f| usize::try_from(f).is_ok_and(|f| faces.contains(&f) && fitted(&f)))
    };
    if body.shell_count() != 1 || !body.edge_faces_and_points().iter().any(|(on, _)| run_on(on)) {
        return Ok(None);
    }
    if crate::rigor::rigor() == crate::rigor::Rigor::Fast {
        crate::rigor::worded_by_rigor();
        return Ok(None);
    }
    let made = by_wall(body, sb, order, faces, along)?;
    if along > 0.0 || faces.len() != body.face_count() || made.as_ref().is_some_and(|m| m.edge_count() == body.edge_count()) {
        return Ok(made);
    }
    let (flat, walls): (Vec<usize>, Vec<usize>) = faces.iter().partition(|&&f| body.planar_face(f).is_some());
    if flat.is_empty() || walls.is_empty() {
        return Ok(None);
    }
    let Some(made) = by_wall(body, sb, order, &walls, along)? else { return Ok(None) };
    let last: Vec<usize> = flat.iter().flat_map(|&f| came_from(&made, f)).collect();
    let Some(Some((ended, _))) = unless_stopped(crate::offset_backend::offset_faces_numbered(&made, &last, along))? else { return Ok(None) };
    Ok(Some(crate::record::after(ended, &made, &crate::record::counts(&[body]))))
}

/// `body` with `faces` moved by `along` in one step: the wall on them joined or cut away. `None`
/// where that cannot be made, or takes or gives anything but the wall.
///
/// # Errors
/// A stop.
fn by_wall(body: &Body, sb: &Brep, order: Option<&Order>, faces: &[usize], along: f64) -> Result<Option<Body>> {
    use crate::swept_face::unless_stopped;
    let Some((wall, on)) = unless_stopped(crate::offset_backend::wall_on(body, sb, order, faces, along))? else { return Ok(None) };
    let how = if along < 0.0 { BoolOp::Cut } else { BoolOp::Union };
    let Some(Some(step)) = unless_stopped(crate::boolean(body, &wall, how))? else { return Ok(None) };
    let Some(made) = crate::delete_face::on_neighbours(body, step, |g| on.get(g).copied().flatten())? else { return Ok(None) };
    let volume = |b: &Body| unless_stopped(b.measured_volume());
    let (Some(before), Some(space), Some(after)) = (volume(body)?, volume(&wall)?, volume(&made)?) else { return Ok(None) };
    let clean = (after - before - space.copysign(along)).abs() <= WALL_SHARE * space;
    if !clean || made.shell_count() != 1 || !faces.iter().all(|&f| came_from(&made, f).next().is_some()) {
        return Ok(None);
    }
    let history = made.history().cloned();
    Ok(Some(crate::offset_backend::moved_faces(made, history, body, faces)))
}

/// The faces of `made` that are pieces of face `face` of the body before.
fn came_from(made: &Body, face: usize) -> impl Iterator<Item = usize> + '_ {
    let faces = made.history().map_or(&[][..], |h| &h.faces[..]);
    faces.iter().enumerate().filter(move |(_, f)| f.origins.contains(&FaceOrigin::Face { operand: 0, face })).map(|(i, _)| i)
}
