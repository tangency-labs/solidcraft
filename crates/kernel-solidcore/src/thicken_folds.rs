//! Thicken over a straight fold whose two walls, run on along their own surfaces, never meet
//! (tangency-labs/solidcraft#9747).
//!
//! Over the outer side of a fold the kernel runs each face's offset on along its own surface until
//! the two meet. Two arcs that meet at a corner bend away from each other there: past some
//! thickness the circles don't reach each other any more, and the wall was refused. Such a sheet is
//! parted at its folds here, each piece is thickened by itself, and each fold is closed by the
//! corner its two walls make when they run on straight from where they end. A fold whose two walls
//! still meet keeps the corner that follows them: the sheet is parted there only where it can't be
//! thickened otherwise.

use cad_geom::sheet_walls::{FoldCorner, fold_corner};
use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_geom::prelude::*;

use crate::history::{FaceOrigin, History};
use crate::surfaces::{Pieces, loses_a_face, taken, thicken_opposite_sides, thicken_walls, with_every_face};
use crate::{Body, KernelError, Result, record};

/// The most folds a sheet is parted at: each costs a wall and two unions on a sheet that was
/// refused.
const MOST_FOLDS: usize = 64;

/// How far the normal of a face may turn along a straight fold, as a length of unit vectors: a
/// plane's or cylinder's doesn't turn at all. Where it does, the fold's corner is no prism.
const SAME_NORMAL: f64 = 1e-9;

/// A straight fold of the sheet that opens on the wall's side.
struct Fold {
    edge: usize,
    /// The two faces it is between.
    faces: [usize; 2],
    /// Where the first face's walk comes to it, and how far it runs from there.
    start: Vec3,
    length: f64,
    /// The corner over it, in the plane square to it.
    corner: FoldCorner,
}

/// The wall of the sheet `body`, refused as a whole, closed at each straight fold that opens on its
/// side, and whose two walls don't meet, by the corner they make running on straight. Half to each
/// side where `symmetric`. `None` where the sheet has no such fold, a fold doesn't part it, or what
/// comes out is not one solid with every face of the sheet.
pub(crate) fn thicken_over_folds(body: &Body, thickness: f64, symmetric: bool, every_wall: bool) -> Result<Option<Body>> {
    if !body.is_surface() || body.face_count() < 2 {
        return Ok(None);
    }
    if symmetric {
        let opens = |side: f64| Ok::<_, KernelError>(!open_folds(body, side)?.is_empty());
        if !opens(thickness)? && !opens(-thickness)? {
            return Ok(None);
        }
        return kept(body, thickness, symmetric, thicken_opposite_sides(body, thickness)?.0);
    }
    let folds = open_folds(body, thickness)?;
    if folds.is_empty() || folds.len() > MOST_FOLDS {
        return Ok(None);
    }
    let mut apart = Vec::new();
    for fold in &folds {
        if !walls_meet(body, fold, thickness)? {
            apart.push(fold);
        }
    }
    let every: Vec<&Fold> = folds.iter().collect();
    if !apart.is_empty() && apart.len() < every.len() {
        match over_folds(body, &apart, thickness, every_wall) {
            Ok(None) => {}
            Err(e) if !matches!(e, KernelError::Stopped(_)) => {}
            answer => return answer,
        }
    }
    over_folds(body, &every, thickness, every_wall)
}

/// Whether the walls of the two faces beside `fold`, run on along their own surfaces, meet over
/// it: the two alone are thickened as one sheet.
fn walls_meet(body: &Body, fold: &Fold, thickness: f64) -> Result<bool> {
    let [one, other] = fold.faces;
    let pair = taken(body, body.record(), &[(one, false), (other, false)])?;
    match crate::offset_backend::thicken(&pair, thickness, false) {
        Ok(wall) => Ok(!loses_a_face(&pair, &wall)),
        Err(e @ KernelError::Stopped(_)) => Err(e),
        Err(_) => Ok(false),
    }
}

/// The wall of `body` to one side, parted at `folds` and closed there by their corners.
fn over_folds(body: &Body, folds: &[&Fold], thickness: f64, every_wall: bool) -> Result<Option<Body>> {
    let r = body.record();
    let mut cut = vec![false; r.edges.len()];
    for fold in folds {
        if let Some(slot) = cut.get_mut(fold.edge) {
            *slot = true;
        }
    }
    let runs = Pieces::parted(r, &[], &cut);
    let run_of = |face: usize| runs.piece.get(face).copied().flatten();
    if folds.iter().any(|Fold { faces: [one, other], .. }| run_of(*one) == run_of(*other)) {
        return Ok(None);
    }
    let mut groups = vec![Vec::new(); runs.count];
    for f in 0..r.faces.len() {
        let Some(group) = run_of(f).and_then(|run| groups.get_mut(run)) else { return Ok(None) };
        group.push((f, false));
    }
    // Each run's wall, followed by the corners at the folds that start from it: two walls touch
    // only along the fold's edge until its corner is between them.
    let mut parts = Vec::new();
    for (run, picked) in groups.iter().enumerate() {
        let part = taken(body, r, picked)?;
        let wall = thicken_walls(&part, thickness, false, every_wall)?;
        let history = wall.history().cloned().zip(part.history()).and_then(|(mut h, inner)| h.substitute(0, inner).ok().map(|()| h));
        parts.push(wall.with_checked_history(history, &record::counts(&[body])));
        for fold in folds.iter().filter(|Fold { faces: [one, _], .. }| run_of(*one) == Some(run)) {
            parts.push(corner_solid(body, fold)?);
        }
    }
    let whole = crate::union_all(&parts.iter().collect::<Vec<_>>())?;
    let history = whole.history().cloned().and_then(|h| over_the_sheet(h, &parts));
    kept(body, thickness, false, whole.with_checked_history(history, &record::counts(&[body])))
}

/// `whole` where it is one solid that has every face of the sheet.
fn kept(body: &Body, thickness: f64, symmetric: bool, whole: Body) -> Result<Option<Body>> {
    if whole.is_surface() || whole.material_region_count() != 1 || loses_a_face(body, &whole) {
        return Ok(None);
    }
    with_every_face(body, &|_| thickness, symmetric, whole).map(Some)
}

/// `history` of the union of `parts`, each made from the one sheet, as a history over that sheet.
fn over_the_sheet(mut history: History, parts: &[Body]) -> Option<History> {
    for (i, part) in parts.iter().enumerate().rev() {
        history.substitute(i, part.history()?).ok()?;
    }
    history.renumber(&vec![Some(0); parts.len()], 1).ok()?;
    Some(history)
}

/// The straight folds between two faces of the sheet that open on the side `thickness` grows to,
/// along which neither face's normal turns.
fn open_folds(body: &Body, thickness: f64) -> Result<Vec<Fold>> {
    let r = body.record();
    let mut side = vec![true; r.faces.len()];
    for shell in &r.shells {
        if let solidcore_record::brep::Shell::Faces { faces, .. } = shell {
            for f in faces {
                if let Some(slot) = side.get_mut(f.face as usize) {
                    *slot = f.forward;
                }
            }
        }
    }
    let mut folds = Vec::new();
    for (edge, e) in r.edges.iter().enumerate() {
        let [u, v] = e.uses.as_slice() else { continue };
        let (one, other) = (u.face as usize, v.face as usize);
        if one == other {
            continue;
        }
        let Some(line) = body.edge_line(edge) else { continue };
        let Some(first) = steady_normal(body, one, line.start, line.end)? else { continue };
        let Some(second) = steady_normal(body, other, line.start, line.end)? else { continue };
        // A face's walk is its loops' order about the side its shell uses it by.
        let runs_along = side.get(one).is_some_and(|forward| u.upper != *forward);
        let (start, along) = if runs_along { (line.start, line.direction) } else { (line.end, -line.direction) };
        let length = (line.end - line.start).length();
        if let Some(corner) = fold_corner(a3(along), [a3(first), a3(second)], thickness) {
            folds.push(Fold { edge, faces: [one, other], start, length, corner });
        }
    }
    Ok(folds)
}

fn a3(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// The normal of `face` along the segment from `start` to `end`, `None` where it turns on the way.
fn steady_normal(body: &Body, face: usize, start: Vec3, end: Vec3) -> Result<Option<Vec3>> {
    let mut steady: Option<Vec3> = None;
    for i in 0..=4 {
        let at = start + (end - start) * (f64::from(i) / 4.0);
        let Some(normal) = body.face_normal_at(face, at)? else { return Ok(None) };
        match steady {
            None => steady = Some(normal),
            Some(first) if (first - normal).length() > SAME_NORMAL => return Ok(None),
            Some(_) => {}
        }
    }
    Ok(steady)
}

/// The solid over `fold`: between the two walls' ends and the planes they run on along. Its two
/// outer faces come from the fold's edge, the others end up inside the wall or on its rims.
fn corner_solid(body: &Body, fold: &Fold) -> Result<Body> {
    let plane = Plane { origin: fold.start, x: Vec3::from(fold.corner.x), y: Vec3::from(fold.corner.y) };
    let corners = fold.corner.corners.map(|[x, y]| Vec2::new(x, y));
    let region = Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() };
    let made = crate::extrude(&plane, &[region], 0.0, fold.length)?;
    let [solid] = made.as_slice() else { return Err(KernelError::Failed("thicken: the corner over a fold is not one solid".into())) };
    let faces = solid.history().map(|h| {
        h.faces
            .iter()
            .map(|f| match f.origins.as_slice() {
                [FaceOrigin::Profile { segment: 1 | 2 }] => record::generated(vec![FaceOrigin::Edge { operand: 0, edge: fold.edge }]),
                _ => record::generated(Vec::new()),
            })
            .collect::<Vec<_>>()
    });
    let edges = vec![Vec::new(); solid.edge_count()];
    let history = faces.map(|faces| record::of_faces(solid.kernel_record(), 1, faces, &edges));
    Ok(solid.clone().with_checked_history(history, &record::counts(&[body])))
}
