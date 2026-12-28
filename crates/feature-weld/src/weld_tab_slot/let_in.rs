//! A lid let in flush between the walls of a folded box (W419, B7-10, B7-11): each wall has a rim of its
//! own, open at the corners, so no face of the box has the hole a slot is read from. The gap is read from
//! the lid's own sides instead and runs on through the corners, as a weld fills them.

use solidcraft_kernel::PointClass;

use super::{
    Body, BoolOp, Loop2, OFF_EDGE, Region2, Result, Seg2, SlotRefusal, TabInSlot, Vec2, across_from, affine, extrude_planar_regions, planar_faces_on,
    planar_regions_boolean, zone,
};
use crate::weld_joints::DEFAULT_REACH_MM;

/// The lid let in flush between walls that `a` and `b` are, either way round: one of `faces` of `a` the lid's
/// top or a wall's rim. True where `a` is the walls.
///
/// # Errors
/// The kernel's failure reading the faces.
pub(crate) fn lid_let_in(a: &Body, faces: &[usize], b: &Body) -> Result<Option<(TabInSlot, bool)>> {
    for &f in faces {
        if let Some(slot) = lid_between_walls(b, a, f)? {
            return Ok(Some((slot, false)));
        }
        let Some(plane) = a.planar_face(f) else { continue };
        for g in planar_faces_on(b, &plane, zone()?)? {
            if let Some(slot) = lid_between_walls(a, b, g.face)? {
                return Ok(Some((slot, true)));
            }
        }
    }
    Ok(None)
}

/// `lid`, its top the face `top`, as a tab in a slot between `walls`: every side of the top straight, with a
/// wall upright beside it no farther off than joints are looked for, its rim in the top's plane. The gap is as
/// deep as the lid, or as the wall where that is less. None for anything else.
/// shortcut: a lid with rounded corners, and walls that are parts of their own, are not read; upgrade when
/// such a box is asked for.
///
/// # Errors
/// The kernel's failure reading the faces or making the walls.
pub(crate) fn lid_between_walls(walls: &Body, lid: &Body, top: usize) -> Result<Option<TabInSlot>> {
    let zone = zone()?;
    let o = [0.0; 3];
    let Some(plane) = lid.planar_face(top) else { return Ok(None) };
    let Some(face) = planar_faces_on(lid, &plane, zone)?.into_iter().find(|f| f.face == top) else { return Ok(None) };
    let normal: [f64; 3] = face.outward.into();
    let rims: Vec<usize> = planar_faces_on(walls, &plane, zone)?
        .into_iter()
        .filter(|f| affine::distance_along(o, normal, f.outward.into()) > 0.0)
        .map(|f| f.face)
        .collect();
    let [region] = &face.regions[..] else { return Ok(None) };
    let mut sides: Vec<[Vec2; 2]> = Vec::new();
    for seg in &region.outer.segs {
        let Seg2::Line { a, b } = *seg else { return Ok(None) };
        sides.push([a, b]);
    }
    if rims.is_empty() || sides.len() < 3 {
        return Ok(None);
    }
    let Some(ccw) = affine::loop_signed_area(&region.outer)?.sign() else { return Ok(None) };
    let (x, y): ([f64; 3], [f64; 3]) = (plane.x.into(), plane.y.into());
    let down = affine::parallelogram_point(o, normal, o, -1.0, 0.0);
    let shifted = |p: [f64; 3], along: [f64; 3], by: f64| affine::parallelogram_point(p, along, o, by, 0.0);
    // how thick `body` is under its flat top at `p`
    let thick = |body: &Body, p: [f64; 3]| -> Result<Option<f64>> {
        Ok(match body.face_hits_by_ray(shifted(p, normal, 1.0), down)?.as_slice() {
            [first, under, ..] => Some(under.distance - first.distance).filter(|t| *t > zone),
            _ => None,
        })
    };

    // each side's way out of the lid in the plane, the gap to its wall and the wall's thickness
    let mut read: Vec<(Vec2, f64, f64)> = Vec::new();
    let mut beside: Vec<([f64; 3], [f64; 3], f64)> = Vec::new();
    let mut depth = f64::INFINITY;
    for &[a, b] in &sides {
        let step = b - a;
        let (dx, dy) = (step.x, step.y);
        let long = (dx * dx + dy * dy).sqrt();
        if long <= zone {
            return Ok(None);
        }
        let turn = if ccw { 1.0 } else { -1.0 };
        let out = Vec2::new(turn * dy / long, -turn * dx / long);
        let away = affine::parallelogram_point(o, x, y, out.x, out.y);
        let mut side: Option<(f64, f64)> = None;
        for t in [0.5, 0.25, 0.75] {
            let on = affine::parallelogram_point(plane.origin.into(), x, y, a.x + dx * t, a.y + dy * t);
            // (no wall there: a side open to the air)
            let (gap, wall) = match across_from(walls, normal, on, away, 10.0 * zone) {
                Ok(found) => found,
                Err(SlotRefusal::Invalid(_)) => return Ok(None),
                Err(e) => return Err(e),
            };
            let level = walls.closest_to_point(&rims, &[], on)?.is_some_and(|c| c.distance <= gap + OFF_EDGE);
            let even = side.is_none_or(|(g, _)| (g - gap).abs() <= OFF_EDGE);
            if gap > DEFAULT_REACH_MM || !wall.is_finite() || !level || !even {
                return Ok(None);
            }
            if side.is_none() {
                let (Some(own), Some(high)) = (thick(lid, shifted(on, away, -OFF_EDGE))?, thick(walls, shifted(on, away, gap + wall / 2.0))?) else {
                    return Ok(None);
                };
                depth = depth.min(own).min(high);
                side = Some((gap, wall));
                beside.push((on, away, gap));
            }
        }
        let Some((gap, wall)) = side else { return Ok(None) };
        read.push((out, gap, wall));
    }
    // the gap runs straight down: no bend of the lid or of a wall under it
    for (on, away, gap) in beside.into_iter().filter(|b| b.2 > 10.0 * zone) {
        let p = shifted(shifted(on, away, gap / 2.0), down, depth / 2.0);
        for body in [lid, walls] {
            if body.classify_point(p.into())? != PointClass::Outside {
                return Ok(None);
            }
        }
    }

    // the lid's outline with each side moved out: to the walls, and past them
    let moved = |past: &dyn Fn(&(Vec2, f64, f64)) -> f64| -> Option<Region2> {
        let n = sides.len();
        let mut corners = Vec::new();
        for (i, [at, _]) in sides.iter().enumerate() {
            let (before, after) = (read.get((i + n - 1) % n)?, read.get(i)?);
            // (two sides in one line meet at no corner)
            corners.push(cad_geom::section_points::moved_corner(*at, (before.0, past(before)), (after.0, past(after)))?);
        }
        Some(Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() })
    };
    let (Some(hole), Some(outside)) = (moved(&|side| side.1), moved(&|side| side.1 + side.2)) else { return Ok(None) };
    let ring = planar_regions_boolean(&[outside], std::slice::from_ref(&hole), BoolOp::Cut, zone)?;
    let [plane_normal, _] = affine::frame_axes(y, x)?;
    let (start, end) = if affine::distance_along(o, plane_normal, normal) >= 0.0 { (-depth, 0.0) } else { (0.0, depth) };
    let made = extrude_planar_regions(&plane, &ring, start, end)?;
    let tab = Region2 { outer: region.outer.clone(), holes: Vec::new() };
    Ok(Some(TabInSlot { plane, normal, hole, tab, depth, walls: Some(made), bores: Vec::new(), others: Vec::new() }))
}
