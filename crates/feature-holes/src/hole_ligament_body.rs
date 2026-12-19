//! Exact B-rep body reads for [`crate::hole_ligament`]: how far a hole's walls lie from the
//! rest of the body's boundary (#24216).

use cad_values::Vec3;
use solidcraft_kernel::{
    Body, FaceSurface, KernelError, Members, PointClass, Result, cone_face, cylinder_between_rims, face_surface, faces_closest, point_closest,
};

use crate::hole_ligament::{self, HoleBody, HoleLigament, Near, Piece};

/// An exact B-rep body, read for the hole query.
struct Reader<'a>(&'a Body);

impl HoleBody for Reader<'_> {
    type Error = KernelError;

    fn face_count(&self) -> usize {
        self.0.face_count()
    }

    /// The face's cylinder, else its cone.
    fn piece(&self, face: usize) -> Option<Piece> {
        let body = self.0;
        let (c, cylinder) = cylinder_between_rims(body, face).map(|c| (c, true)).or_else(|| cone_face(body, face).map(|(c, _)| (c, false)))?;
        Some(Piece {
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

    fn closest(&self, hole: &[usize], others: &[usize]) -> Result<Option<Near>> {
        let near = faces_closest(self.0, hole, self.0, others)?;
        Ok(near.map(|d| Near { distance: d.distance, from: d.from.into(), to: d.to.into() }))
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

    fn tolerance(&self) -> f64 {
        self.0.tolerance()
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
/// [`solidcraft_kernel::KernelError::Failed`] for a B-rep body the kernel can't take and when the
/// kernel can't give the distance.
pub fn hole_ligament(body: &Body, origin: Vec3, axis: Vec3, reach: f64, max_radius: f64) -> Result<Option<HoleLigament>> {
    if body.is_mesh() || body.is_surface() {
        return Ok(None);
    }
    hole_ligament::hole_ligament(&Reader(body), body.size(), origin.into(), axis.into(), reach, max_radius)
}

#[cfg(test)]
#[path = "hole_ligament_body_tests.rs"]
mod tests;
