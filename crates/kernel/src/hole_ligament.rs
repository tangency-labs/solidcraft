//! The solid wall around a round hole (#24216): how far a hole's walls lie from the rest of the
//! body's boundary, on the exact B-rep. A fastener's edge distance is this wall.
//!
//! The geometry is solidcore's ([`solidcore_ops::hole_ligament`]): it finds the hole among the
//! body's cylinders and cones about the axis, measures from it to every other face but the
//! planes square to the axis, and drops the faces with open air behind them. This module reads
//! the body for it (`Reader`: each face's cylinder or cone from its rims, a plane's normal, the
//! exact distances between faces, a face's outward normal, whether a point is outside) and keeps
//! the result in the kernel's own types. A hole entering an inclined face is not found at all: a
//! piece of the hole needs two circular rims square to the axis ([`cylinder_between_rims`]), so
//! the result is `None`. A counterbore entering an inclined face is no piece of the hole either,
//! so only the bore is read.
//!
//! The line helpers ([`line_coaxial`], [`line_behind`]) are the checks a fastener's axis asks of
//! the parts about it.

use solidcore_ops::hole_ligament as ops;
use solidcore_record::Vec3;

use crate::distance::{Members, faces_closest, point_closest};
use crate::surface_kind::{FaceSurface, face_surface};
use crate::topo::{cone_face, cylinder_between_rims};
use crate::{Body, KernelError, PointClass, Result};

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

impl From<ops::Ligament> for Ligament {
    fn from(l: ops::Ligament) -> Ligament {
        Ligament { distance: l.distance, from: Vec3::from(l.from), to: Vec3::from(l.to), face: l.face }
    }
}

impl From<ops::HoleLigament> for HoleLigament {
    fn from(h: ops::HoleLigament) -> HoleLigament {
        HoleLigament { faces: h.faces, radius: h.radius, gap: h.gap, nearest: h.nearest.map(Ligament::from), dropped: h.dropped }
    }
}

/// An exact B-rep body, read for the hole query.
struct Reader<'a>(&'a Body);

impl ops::HoleBody for Reader<'_> {
    type Error = KernelError;

    fn face_count(&self) -> usize {
        self.0.face_count()
    }

    /// The face's cylinder, else its cone.
    fn piece(&self, face: usize) -> Option<ops::Piece> {
        let body = self.0;
        let (c, cylinder) = cylinder_between_rims(body, face).map(|c| (c, true)).or_else(|| cone_face(body, face).map(|(c, _)| (c, false)))?;
        Some(ops::Piece {
            axis_point: c.axis_point.into(),
            axis: c.axis.vec().into(),
            radius: c.radius,
            start: c.start,
            end: c.end,
            internal: c.internal,
            cylinder,
        })
    }

    fn plane_normal(&self, face: usize) -> Option<[f64; 3]> {
        match face_surface(self.0, face) {
            Some(FaceSurface::Plane { normal, .. }) => Some(normal.vec().into()),
            _ => None,
        }
    }

    fn closest(&self, hole: &[usize], others: &[usize]) -> Result<Option<ops::Near>> {
        let near = faces_closest(self.0, hole, self.0, others)?;
        Ok(near.map(|d| ops::Near { distance: d.distance, from: d.from.into(), to: d.to.into() }))
    }

    fn distance_to_face(&self, at: [f64; 3], face: usize) -> Option<f64> {
        point_closest(Vec3::from(at), self.0, Members::Faces(&[face])).ok().flatten().map(|hit| hit.distance)
    }

    /// A plane's own normal, else the kernel's.
    fn outward(&self, face: usize, at: [f64; 3]) -> Option<[f64; 3]> {
        match face_surface(self.0, face) {
            Some(FaceSurface::Plane { normal, .. }) => Some(normal.vec().into()),
            _ => self.0.face_normal_at(face, Vec3::from(at)).ok().flatten().map(Into::into),
        }
    }

    fn is_outside(&self, at: [f64; 3]) -> bool {
        self.0.classify_point(Vec3::from(at)).map_or(true, |class| matches!(class, PointClass::Outside))
    }
}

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
    let found = ops::hole_ligament(&Reader(body), body.size(), origin.into(), axis.into(), reach, max_radius)?;
    Ok(found.map(HoleLigament::from))
}

/// Whether a part seated at `point`, its own axis `direction`, is coaxial with the line through
/// `origin` along the unit `axis`: `direction` is `axis` either way round within `axis_tol` (unit
/// vectors) and `point` is within `line_tol` mm of the line.
pub fn line_coaxial(origin: [f64; 3], axis: [f64; 3], point: [f64; 3], direction: [f64; 3], axis_tol: f64, line_tol: f64) -> bool {
    ops::coaxial(origin, axis, point, direction, axis_tol, line_tol)
}

/// Whether `point` is at or behind `origin` along `axis`, to within `tol` mm: not in front of it,
/// the way a tool along `axis` goes.
pub fn line_behind(origin: [f64; 3], axis: [f64; 3], point: [f64; 3], tol: f64) -> bool {
    ops::behind(origin, axis, point, tol)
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

    /// The line checks are solidcore's: a part is coaxial on either way round of the axis and on
    /// the line, and behind a seat when it is not in front of it.
    #[test]
    fn the_line_checks_are_the_kernels() {
        let (origin, z) = ([0.0, 0.0, 10.0], [0.0, 0.0, 1.0]);
        assert!(super::line_coaxial(origin, z, [0.0, 0.0, 4.0], [0.0, 0.0, -1.0], 1e-6, 1e-3));
        assert!(!super::line_coaxial(origin, z, [0.5, 0.0, 4.0], z, 1e-6, 1e-3));
        assert!(super::line_behind(origin, z, [3.0, 0.0, 4.0], 1e-3));
        assert!(!super::line_behind(origin, z, [0.0, 0.0, 11.0], 1e-3));
    }
}
