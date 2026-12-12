//! How far a cylinder reaches along a direction square to its axis, and the tangent that bounds it
//! there: what a drawing's overall size measures to where a body's extreme is round, the tangent
//! of an arc seen end-on or a cylinder's silhouette seen from the side.

use cad_values::Vec3;
use solidcraft_math::prelude::*;

use crate::{Refused, Result};

/// How far from square to a cylinder's unit axis a unit direction may be, by their dot product,
/// for the cylinder to have a tangent plane square to it.
pub const SQUARE: f64 = 1e-9;

/// A cylinder: a point on its axis, its axis (any length but zero) and its radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Round {
    pub origin: Vec3,
    pub axis: Vec3,
    pub radius: f64,
}

fn refused(reason: &'static str) -> Refused {
    Refused { operation: "round reach", reason }
}

impl Round {
    /// Where the cylinder's centre is along the unit direction `along`, from the origin, when
    /// `along` is square to its axis; and its unit axis.
    fn centre_along(&self, along: Vec3) -> Result<(f64, Vec3)> {
        let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
        if !(finite(self.origin) && finite(along) && self.radius.is_finite() && self.radius > 0.0) {
            return Err(refused("a cylinder has a finite point and a radius over 0, and the direction is finite"));
        }
        let axis = self.axis.normalized().ok_or_else(|| refused("the cylinder's axis is zero or not finite"))?;
        if axis.dot(along).abs() > SQUARE {
            return Err(refused("the cylinder's axis isn't square to the direction to measure: it has no tangent square to it"));
        }
        Ok((self.origin.dot(along), axis))
    }

    /// The offsets from the origin along the unit direction `along` of the cylinder's two tangent
    /// planes square to it, the lower first: how far the cylinder reaches each way along it; and
    /// its unit axis. Refused when `along` isn't square to the axis, where the cylinder has no
    /// such tangent.
    pub fn reach_along(&self, along: Vec3) -> Result<([f64; 2], Vec3)> {
        let (centre, axis) = self.centre_along(along)?;
        Ok(([centre - self.radius, centre + self.radius], axis))
    }

    /// The tangent of the cylinder square to the unit direction `along`, on the side away from the
    /// point `other` (what the dimension measures to from it): the unit way from the axis to it,
    /// `along` or its reverse, and the point on it level with the cylinder's origin. Refused when
    /// `along` isn't square to the axis, or when `other` is level with the axis along it (within
    /// `tol`), where away from it is neither side.
    pub fn tangent_away(&self, along: Vec3, other: Vec3, tol: f64) -> Result<(Vec3, Vec3)> {
        let (centre, _) = self.centre_along(along)?;
        let gap = other.dot(along) - centre;
        if !gap.is_finite() || gap.abs() <= tol {
            return Err(refused("the other end is level with the cylinder's axis: neither of its tangents is away from it"));
        }
        let way = if gap > 0.0 { -along } else { along };
        Ok((way, self.origin + way * self.radius))
    }
}

#[cfg(test)]
#[path = "round_reach_tests.rs"]
mod tests;
