//! Guide alignment and crossing geometry for a loft through boundary curves.
use cad_geom::vec_geom::Vec3Geom;
use solidcore_record::Vec3;

/// Direction of a non-degenerate straight guide.
pub struct StraightGuide(Vec3);

impl StraightGuide {
    /// Orient the guide from its first point to its last.
    pub fn new(a: Vec3, b: Vec3) -> Option<Self> {
        (b - a).normalized().map(Self)
    }
    /// A parallel edge does not give a unique crossing.
    pub fn crosses(&self, tangent: Vec3) -> bool {
        tangent
            .normalized()
            .is_some_and(|t| t.cross(self.0).len() > 1e-6)
    }
    /// Put two intersections in guide order.
    pub fn ordered(&self, first: Vec3, last: Vec3) -> (Vec3, Vec3) {
        if (last - first).dot(self.0) > 0.0 {
            (first, last)
        } else {
            (last, first)
        }
    }
}

/// Normal of a support with orthonormal plane axes.
pub fn plane_normal(x: Vec3, y: Vec3) -> Vec3 {
    x.cross(y)
}

/// Unit normal at a regular point of the support surface.
pub fn unit_normal(su: Vec3, sv: Vec3) -> Option<Vec3> {
    su.cross(sv).normalized()
}

/// Unit direction for evaluating normal curvature along the projected rail.
pub fn tangent_direction(tangent: Vec3, normal: Vec3) -> Option<Vec3> {
    (tangent - normal * tangent.dot(normal)).normalized()
}

/// Conditions at one end of the guide.
#[derive(Clone, Copy)]
pub struct GuideEnd {
    /// Fixed contact point.
    pub point: Vec3,
    /// Unit normal of the support.
    pub normal: Vec3,
    /// Normal curvature for G2, absent for G1.
    pub curvature: Option<f64>,
}

/// Correct the endpoint derivatives without moving the endpoint. For degree d the speed is
/// d|P1-P0|, and the normal acceleration after projecting P1 is d(d-1) times P2's height.
pub fn align_guide_controls(points: &mut [[f64; 3]], support: GuideEnd, reversed: bool) {
    let degree = points.len().saturating_sub(1);
    let index = |offset: usize| {
        if reversed {
            degree.saturating_sub(offset)
        } else {
            offset
        }
    };
    let Some(first) = points.get_mut(index(1)).filter(|_| degree >= 1) else {
        return;
    };
    let delta = Vec3::from(*first) - support.point;
    let tangent = delta - support.normal * delta.dot(support.normal);
    *first = (support.point + tangent).into();
    if let (Some(curvature), Some(second)) = (
        support.curvature,
        points.get_mut(index(2)).filter(|_| degree >= 2),
    ) {
        let height = curvature * tangent.len2() * degree as f64 / (degree - 1) as f64;
        let delta = Vec3::from(*second) - support.point;
        *second =
            (Vec3::from(*second) + support.normal * (height - delta.dot(support.normal))).into();
    }
}
