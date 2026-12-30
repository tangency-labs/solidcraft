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
use crate::{Body, BoolOp, KernelError, Result};
use solidcraft_smlib::Brep;
use solidcraft_smlib::history::Order;

/// How far the volume may be off, as a share of the wall's: the measured volumes of fitted faces.
const WALL_SHARE: f64 = 1e-6;

/// `body` with `faces` moved by `along`, from a wall on them. `sb` is the SMLib form `body` keeps
/// and `order` its numbering. Where every face is picked the wall closes round the body or follows it
/// inside. The join or cut can leave an edge in pieces, which are made one again ([`edges_joined`]).
/// `None` where no two fitted picks share an edge, for a body of several solids or with a hollow in
/// it, and where the wall or the body with it cannot be made.
///
/// # Errors
/// A stop.
pub(crate) fn moved(body: &Body, sb: &Brep, order: Option<&Order>, faces: &[usize], along: f64) -> Result<Option<Body>> {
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
    by_wall(body, sb, order, faces, along)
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
    let made = edges_joined(body, made)?;
    let history = made.history().cloned();
    Ok(Some(crate::offset_backend::moved_faces(made, history, body, faces)))
}

/// `made` with the edges the join or cut left in pieces made one again, so that the moved body has
/// the edges of `body`. A body whose edges can't all be joined is right as it is, and stays so.
///
/// # Errors
/// A stop.
fn edges_joined(body: &Body, made: Body) -> Result<Body> {
    if made.edge_count() <= body.edge_count() {
        return Ok(made);
    }
    let record = made.record();
    let mut ends = vec![0usize; record.vertices.len()];
    for v in record.edges.iter().flat_map(|e| e.vertices) {
        if let Some(n) = usize::try_from(v).ok().and_then(|v| ends.get_mut(v)) {
            *n += 1;
        }
    }
    let between: Vec<usize> = ends.iter().enumerate().filter(|(_, n)| **n == 2).map(|(v, _)| v).collect();
    let join = || {
        let form = made.ops_body_result("offset faces", || KernelError::Failed("offset faces: the moved part has no exact form".into()))?;
        let (ops, order) = &*form;
        let failed = |e: solidcore_ops::Error| KernelError::Failed(format!("offset faces: joining the edges: {e}"));
        let (joined, edit) = solidcore_ops::stitch::join_edges_at(ops, order, &between).map_err(failed)?;
        let (record, _) = joined.to_record().map_err(failed)?;
        let one = crate::record::body_from_ops_edit(record, edit, &std::collections::BTreeSet::new(), &made)?;
        Ok(crate::record::after(one, &made, &crate::record::counts(&[body])))
    };
    let one = crate::swept_face::unless_stopped(join())?;
    Ok(one.filter(|b| b.edge_count() == body.edge_count() && b.history().is_some()).unwrap_or(made))
}

/// The faces of `made` that are pieces of face `face` of the body before.
fn came_from(made: &Body, face: usize) -> impl Iterator<Item = usize> + '_ {
    let faces = made.history().map_or(&[][..], |h| &h.faces[..]);
    faces.iter().enumerate().filter(move |(_, f)| f.origins.contains(&FaceOrigin::Face { operand: 0, face })).map(|(i, _)| i)
}
