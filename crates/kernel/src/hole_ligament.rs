//! The solid wall around a round hole (#24216): how far a hole's walls lie from the rest of the
//! body's boundary, on the exact B-rep. A fastener's edge distance is this wall.
//!
//! The hole is the internal cylinders and cones about one axis that run on from one another (a
//! bore, its countersink or counterbore, a drill point). The wall is measured from them to every
//! other face of the body except the planes square to the axis (the faces a through hole starts
//! and ends on, a counterbore's floor, the floor under a blind hole): it is the wall around the
//! hole, not the floor under a blind hole. The nearest other face is the outer boundary or
//! another hole. Every other face is measured, so a hole that breaks out of a side, or into a
//! cross hole, has a wall of 0, as has a hole entering a curved face about its own axis, met
//! along a circle (a dome, an external cone, a torus on the axis).
//!
//! A hole entering an inclined face is not found at all: a piece of the hole needs two circular
//! rims square to the axis ([`cylinder_between_rims`]), so the result is `None`. A counterbore
//! entering an inclined face is no piece of the hole either, so only the bore is read.
//!
//! A nearest pair is a wall only with material between its ends. The face's outward normal at
//! the far point must face away from the hole, and the point a little past it (1e-3 mm, at least
//! 1e-4 of the body's size, on from the hole) must be outside the body. A wall rising beside the
//! hole, a rib, a boss, the concave foot where one meets the plate (the plate runs on under it:
//! that point is on the boundary) cross open air, so that face is dropped and the wall measured
//! again, unless the distance is 0. A pair that cannot be told stands.
//!
//! Tolerances: a hole's axis is the fastener's when its direction agrees within 1e-6 (unit
//! vectors, about 1e-6 rad) and it lies within 1e-5 of the body's size (at least 1e-5 mm) of the
//! fastener's line; pieces of a hole join when they meet within 1e-4 of the body's size.

use std::collections::HashSet;

use solidcore_record::Vec3;
use solidcraft_geom::Vec3Geom;

use crate::distance::{Members, faces_closest, point_closest};
use crate::surface_kind::{FaceSurface, face_surface};
use crate::topo::{cone_face, cylinder_between_rims};
use crate::{Body, PointClass, Result, affine};

/// A hole in a body, and the wall around it.
#[derive(Clone, Debug, PartialEq)]
pub struct HoleLigament {
    /// The hole's faces (indices in the body's face order): its cylinders and cones.
    pub faces: Vec<usize>,
    /// The radius of the hole's narrowest cylinder (0 for a hole with only cones).
    pub radius: f64,
    /// How far along the axis the hole lies from `origin` (0 when `origin` is within it).
    pub gap: f64,
    /// The nearest other face with material behind it; `None` when the body has no face to measure
    /// to, or every face looked at had open air behind it (`dropped` says how many).
    pub nearest: Option<Ligament>,
    /// How many faces were set aside for having no material between them and the hole.
    pub dropped: usize,
}

/// The shortest distance from a hole's faces to the body's other faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ligament {
    /// The wall's thickness, in mm.
    pub distance: f64,
    /// On the hole's faces.
    pub from: Vec3,
    /// On the other face.
    pub to: Vec3,
    /// The other face, when it could be named (its index in the body's face order).
    pub face: Option<usize>,
}

/// Most faces looked through to name the face the wall ends on.
const MAX_NAMED: usize = 2000;

/// Most faces dropped, one by one, for facing the hole instead of away from it.
const MAX_ROUNDS: usize = 64;

/// The hole of `body` about the line through `origin` along the unit `axis` whose nearest end lies
/// within `reach` mm of `origin` along the axis, and the wall around it. Only cylinders and cones
/// up to `max_radius` count as the hole (a larger bore on the same axis, such as the inside of a
/// cup the fastener goes through the floor of, is not the fastener's hole and is measured to like
/// any other face). `None` for a mesh or surface body and when no such hole is about that line.
///
/// # Errors
///
/// [`crate::KernelError::Failed`] for a B-rep body the kernel can't take and when the kernel can't
/// give the distance.
pub fn hole_ligament(body: &Body, origin: Vec3, axis: Vec3, reach: f64, max_radius: f64) -> Result<Option<HoleLigament>> {
    if body.is_mesh() || body.is_surface() {
        return Ok(None);
    }
    let scale = body.size().max(1.0);
    let along = |p: Vec3| affine::distance_along(origin.into(), axis.into(), p.into());
    let off_axis = |p: Vec3| (p - origin - axis * along(p)).len();
    // +1 when `v` runs along the axis, -1 against it, none when it is not about the axis.
    let sense = |v: Vec3| -> Option<f64> {
        if (v - axis).len() < 1e-6 {
            Some(1.0)
        } else if (v + axis).len() < 1e-6 {
            Some(-1.0)
        } else {
            None
        }
    };
    // Each internal cylinder or cone about the axis: its face, its stretch along the axis, its radius.
    let mut pieces: Vec<(usize, f64, f64, f64)> = Vec::new();
    for face in 0..body.face_count() {
        let found = cylinder_between_rims(body, face).map(|c| (c, true)).or_else(|| cone_face(body, face).map(|(c, _)| (c, false)));
        let Some((c, cylinder)) = found else { continue };
        if !c.internal || c.radius > max_radius || off_axis(c.axis_point) > 1e-5 * scale {
            continue;
        }
        let Some(sign) = sense(c.axis.vec()) else { continue };
        let base = along(c.axis_point);
        let (a, b) = (base + sign * c.start, base + sign * c.end);
        pieces.push((face, a.min(b), a.max(b), if cylinder { c.radius } else { f64::INFINITY }));
    }
    // Pieces that meet along the axis are one hole.
    pieces.sort_by(|x, y| x.1.total_cmp(&y.1));
    let join = 1e-4 * scale;
    let mut holes: Vec<(f64, f64, Vec<usize>, f64)> = Vec::new();
    for (face, lo, hi, radius) in pieces {
        let meets = holes.last().is_some_and(|hole| lo <= hole.1 + join);
        match holes.last_mut() {
            Some(hole) if meets => {
                hole.1 = hole.1.max(hi);
                hole.2.push(face);
                hole.3 = hole.3.min(radius);
            }
            _ => holes.push((lo, hi, vec![face], radius)),
        }
    }
    let gap_to = |lo: f64, hi: f64| {
        if lo > 0.0 {
            lo
        } else if hi < 0.0 {
            -hi
        } else {
            0.0
        }
    };
    let Some((gap, (_, _, faces, radius))) =
        holes.into_iter().map(|hole| (gap_to(hole.0, hole.1), hole)).filter(|(gap, _)| *gap <= reach).min_by(|x, y| x.0.total_cmp(&y.0))
    else {
        return Ok(None);
    };
    let radius = if radius.is_finite() { radius } else { 0.0 };
    // The wall is measured to every face but the hole's own and the planes square to the axis.
    let skip: HashSet<usize> = faces.iter().copied().collect();
    // A plane is square to the axis within 1e-4 (a STEP plane is a little imprecise).
    let square = |face: usize| {
        matches!(face_surface(body, face), Some(FaceSurface::Plane { normal, .. })
            if (normal.vec() - axis).len() < 1e-4 || (normal.vec() + axis).len() < 1e-4)
    };
    let mut others: Vec<usize> = (0..body.face_count()).filter(|face| !skip.contains(face) && !square(*face)).collect();
    let none = |dropped: usize| HoleLigament { faces: faces.clone(), radius, gap, nearest: None, dropped };
    // The face's outward normal at `at`, a point of it: a plane's own, else the kernel's.
    let outward = |face: usize, at: Vec3| -> Option<Vec3> {
        match face_surface(body, face) {
            Some(FaceSurface::Plane { normal, .. }) => Some(normal.vec()),
            _ => body.face_normal_at(face, at).ok().flatten(),
        }
    };
    let mut dropped = 0;
    for _ in 0..MAX_ROUNDS {
        if others.is_empty() {
            return Ok(Some(none(dropped)));
        }
        let Some(near) = faces_closest(body, &faces, body, &others)? else { return Ok(Some(none(dropped))) };
        // The face the wall ends on: the one the far point lies on.
        let mut face = None;
        let mut best = f64::INFINITY;
        for &other in others.iter().take(MAX_NAMED) {
            let Some(hit) = point_closest(near.to, body, Members::Faces(&[other])).ok().flatten() else { continue };
            if hit.distance < best {
                best = hit.distance;
                face = Some(other);
            }
            if best <= 1e-7 * scale {
                break;
            }
        }
        // Material lies between the hole and the far point when the face looks away from the hole
        // and the point just past it is outside the body: otherwise (a wall rising beside the
        // hole, or the concave foot of one) the pair crosses open air and the face is dropped. A
        // touch (distance 0), and a face or point that cannot tell, stand.
        let across = face.and_then(|f| outward(f, near.to)).map(|n| affine::distance_along(near.from.into(), n.into(), near.to.into()));
        let faces_away = across.is_none_or(|d| d > 0.0);
        let past_is_outside = || {
            let step = (near.to - near.from) * (1.0 / near.distance);
            let past = near.to + step * (1e-3_f64).max(1e-4 * scale);
            body.classify_point(past).map_or(true, |class| matches!(class, PointClass::Outside))
        };
        match face {
            Some(f) if near.distance > 1e-6 * scale && !(faces_away && past_is_outside()) => {
                others.retain(|o| *o != f);
                dropped += 1;
            }
            _ => {
                let nearest = Ligament { distance: near.distance, from: near.from, to: near.to, face };
                return Ok(Some(HoleLigament { faces, radius, gap, nearest: Some(nearest), dropped }));
            }
        }
    }
    Ok(Some(none(dropped)))
}

#[cfg(test)]
mod tests {
    use solidcore_record::Vec3;

    use super::hole_ligament;
    use crate::build::box_solid;
    use crate::{Body, BoolOp};

    /// A 60 x 30 x 10 plate, x 0 to 60, y 0 to 30, z 0 to 10.
    fn plate() -> Body {
        box_solid(Vec3::ZERO, Vec3::new(60.0, 30.0, 10.0)).unwrap()
    }

    /// `body` with a cylinder about the vertical line through (`x`, 15), from `z` up, cut out of it.
    fn cut(body: &Body, x: f64, z: f64, radius: f64, height: f64) -> Body {
        let tool = crate::cylinder(Vec3::new(x, 15.0, z), Vec3::Z, radius, height).unwrap();
        crate::boolean(body, &tool, BoolOp::Cut).unwrap().unwrap()
    }

    fn wall(body: &Body, x: f64) -> f64 {
        let hole = hole_ligament(body, Vec3::new(x, 15.0, 10.0), Vec3::Z, 2.0, 100.0).unwrap().expect("a hole");
        hole.nearest.expect("a wall").distance
    }

    /// A through hole 8 mm from the end of the plate: 8 - 3.2 to the end; the top and bottom do not count.
    #[test]
    fn a_through_hole_has_the_wall_to_the_end() {
        let body = cut(&plate(), 8.0, -1.0, 3.2, 12.0);
        let hole = hole_ligament(&body, Vec3::new(8.0, 15.0, 10.0), Vec3::Z, 2.0, 100.0).unwrap().expect("a hole");
        assert!((hole.radius - 3.2).abs() < 1e-9 && hole.gap.abs() < 1e-9, "{hole:?}");
        let near = hole.nearest.expect("a wall");
        assert!((near.distance - 4.8).abs() < 1e-6 && near.face.is_some(), "{near:?}");
        // No hole about another line.
        assert!(hole_ligament(&body, Vec3::new(30.0, 15.0, 10.0), Vec3::Z, 2.0, 100.0).unwrap().is_none());
    }

    /// A counterbore's wider wall is the nearer one; its floor is not a wall.
    #[test]
    fn a_counterbore_is_measured_from_its_wider_wall() {
        let body = cut(&cut(&plate(), 8.0, -1.0, 3.2, 12.0), 8.0, 4.0, 5.5, 7.0);
        assert!((wall(&body, 8.0) - 2.5).abs() < 1e-6);
    }

    /// The floor under a blind hole is not its wall.
    #[test]
    fn a_blind_hole_with_a_thin_floor_has_the_wall_to_the_side() {
        let body = cut(&plate(), 40.0, 2.0, 3.2, 9.0);
        assert!((wall(&body, 40.0) - 11.8).abs() < 1e-6);
    }

    /// A hole that breaks out of the end of the plate has no wall.
    #[test]
    fn a_hole_that_breaks_out_of_a_side_has_no_wall() {
        let body = cut(&plate(), 2.0, -1.0, 3.2, 12.0);
        assert!(wall(&body, 2.0) < 1e-6);
    }

    /// A riser joined to the plate 0.8 mm from the hole's rim is no wall: nothing but air lies
    /// between them. The plate's hole is at x = 40 (rim at 43.2), the riser stands x 44 to 48,
    /// z 10 to 20, across the plate's width. Its near face, 0.8 away, looks at the hole and is
    /// dropped. Its far face, 4.8 away, meets the plate top in a concave foot at (48, 15, 10),
    /// where the plate runs on to x = 60: the point just past it is on the boundary, not outside,
    /// so it is dropped too. The wall is to the sides, 15 - 3.2 = 11.8 (the end is 16.8 away).
    #[test]
    fn a_wall_rising_beside_the_hole_is_not_a_thin_wall() {
        let body = cut(&plate(), 40.0, -1.0, 3.2, 12.0);
        let riser = box_solid(Vec3::new(44.0, 0.0, 10.0), Vec3::new(48.0, 30.0, 20.0)).unwrap();
        let body = crate::boolean(&body, &riser, BoolOp::Union).unwrap().unwrap();
        let hole = hole_ligament(&body, Vec3::new(40.0, 15.0, 10.0), Vec3::Z, 2.0, 100.0).unwrap().expect("a hole");
        let near = hole.nearest.expect("a wall");
        assert!((near.distance - 11.8).abs() < 1e-6, "{near:?}");
    }

    /// A bore wider than `max_radius` on the same axis is not the hole.
    #[test]
    fn a_wider_bore_on_the_axis_is_not_the_hole() {
        let body = cut(&cut(&plate(), 30.0, 4.0, 12.0, 7.0), 30.0, -1.0, 3.2, 12.0);
        let narrow = hole_ligament(&body, Vec3::new(30.0, 15.0, 4.0), Vec3::Z, 2.0, 5.0).unwrap().expect("a hole");
        assert!((narrow.radius - 3.2).abs() < 1e-9, "{narrow:?}");
        let wide = hole_ligament(&body, Vec3::new(30.0, 15.0, 4.0), Vec3::Z, 2.0, 100.0).unwrap().expect("a hole");
        assert!(wide.faces.len() > narrow.faces.len(), "{wide:?} {narrow:?}");
    }
}
