//! The conic in which a plane cuts a cone (not upstream): plain numbers a curve's checks can
//! read without the cone.

use crate::geom::vector3d::{Point3, Vec3};

/// Not upstream (tangency-labs/solidcraft#32271): the conic in which a plane cuts a cone
/// (`surface::cone::Cone::section`), for its exact radius of curvature.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConeSection {
    apex: Point3,
    axis: Vec3,
    cos_squared: f64,
    normal: Vec3,
    least_radius: f64,
}

impl ConeSection {
    /// The section of the cone with its `apex`, unit `axis` and the tangent `tan` of its
    /// semi-angle by the plane square to the unit `normal`, `away` from the apex.
    pub(crate) fn new(apex: Point3, axis: Vec3, tan: f64, normal: Vec3, away: f64) -> Self {
        Self {
            apex,
            axis,
            cos_squared: 1.0 / (1.0 + tan * tan),
            normal,
            least_radius: away * tan,
        }
    }

    /// The conic's smallest radius of curvature: its semi-latus rectum, `d tan(a)` for a plane
    /// `d` from the apex and a semi-angle `a`, however the plane leans. It is the radius at an
    /// ellipse's ends, a parabola's vertex and a hyperbola's.
    #[must_use]
    pub const fn least_radius(&self) -> f64 {
        self.least_radius
    }

    /// The conic's radius of curvature at its point `p`. The conic is where
    /// `(x . axis)² - cos²(a) x . x` vanishes in the plane, `x` taken from the apex, and that is
    /// the length of the form's gradient in the plane over its second derivative along the
    /// conic. A `p` a little off the conic gets no less than [`Self::least_radius`].
    #[must_use]
    pub fn radius_at(&self, p: Point3) -> f64 {
        let x = p - self.apex;
        let half_gradient = self.axis * x.dot(self.axis) - x * self.cos_squared;
        let along = self.normal.cross(half_gradient);
        let length = along.length();
        let along_axis = along.dot(self.axis);
        let bend = (along_axis * along_axis - self.cos_squared * length * length).abs();
        let radius = length * length * length / bend;
        // (straight there, or a point that says nothing: NaN is less than nothing)
        if radius > self.least_radius {
            radius
        } else {
            self.least_radius
        }
    }
}
