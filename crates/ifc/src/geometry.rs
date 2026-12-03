//! Plain geometry carried between the CAD side and IFC: triangle meshes and
//! profile extrusions, with a rigid placement. The meshes, their measures and
//! the cutting of faces into triangles are SolidCore's; this crate keeps what
//! IFC says about them.

pub use crate::faceted_exchange::geometry::Placement;
use crate::faceted_exchange::geometry::{ProfileExtrusion, signed_area as ring_area};
pub use crate::faceted_exchange::triangulate::repair_outer_bound;
pub use solidcraft_kernel::services::faceted_exchange::mesh::{Mesh, Refusal};
pub use solidcraft_kernel::services::faceted_exchange::triangulate::{triangulate, triangulate_face};

/// The sides a whole analytic circle of a file is sampled into.
pub const CIRCLE_SIDES: usize = 36;

/// A profile extruded along a direction: how IFC models most framing geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct Extrusion {
    /// Closed profile polygon in the placement's XY plane, millimetres.
    /// The last point connects back to the first.
    pub profile: Vec<[f64; 2]>,
    /// Closed loops cut out of the profile, in the same plane.
    pub holes: Vec<Vec<[f64; 2]>>,
    /// Analytic-circle provenance for the outer ring, then each hole. Missing entries are
    /// literal polygons; sampled coordinates alone never establish an analytic curve.
    pub analytic_rings: Vec<bool>,
    /// Extrusion depth along `direction`, millimetres.
    pub depth_mm: f64,
    /// Extrusion direction in the placement's frame (usually +Z).
    pub direction: [f64; 3],
    /// Placement of the profile in world coordinates.
    pub placement: Placement,
}

impl Extrusion {
    pub(crate) fn as_profile(&self) -> ProfileExtrusion<'_> {
        ProfileExtrusion {
            profile: &self.profile,
            holes: &self.holes,
            analytic_rings: &self.analytic_rings,
            depth_mm: self.depth_mm,
            direction: self.direction,
            placement: &self.placement,
        }
    }

    /// Signed area of the outer profile polygon (mm²); positive =
    /// counter-clockwise. Holes are not taken off.
    pub fn profile_area_mm2(&self) -> f64 {
        ring_area(&self.profile)
    }

    pub fn volume_mm3(&self) -> f64 {
        self.as_profile().volume_mm3()
    }

    /// Whether the sweep runs along the profile plane's normal (`Some(true)`
    /// when against it): the solids a sketch plus an extrude can rebuild.
    pub fn is_straight(&self) -> Option<bool> {
        self.as_profile().is_straight()
    }

    /// The solid as a closed triangle mesh in world coordinates.
    pub fn to_mesh(&self) -> Result<Mesh, Refusal> {
        self.as_profile().to_mesh()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extrusion_measures_itself() {
        let e = Extrusion {
            profile: vec![[0.0, 0.0], [100.0, 0.0], [100.0, 50.0], [0.0, 50.0]],
            holes: Vec::new(),
            analytic_rings: Vec::new(),
            depth_mm: 2700.0,
            direction: [0.0, 0.0, 1.0],
            placement: Placement::default(),
        };
        assert!((e.profile_area_mm2() - 5000.0).abs() < 1e-9);
        assert!((e.volume_mm3() - 13_500_000.0).abs() < 1e-6);
    }
}
