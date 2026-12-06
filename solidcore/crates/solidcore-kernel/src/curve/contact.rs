//! Certified separation of native curves and fixed points at their local tolerances.
//!
//! Upstream: none.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`NativeSupport`] | none |
//!
//! Positive-weight B-splines lie in their Euclidean control hulls. A direction only
//! chooses a witness: outward-rounded projections must separate the entire hulls.
//! Deviations: no upstream counterpart. No recursion.

use crate::blend::fillet_section::interval::{round_up, Ivl};
use crate::curve::curve::{Curve, CurveKind};
use crate::curve::ellipse::{Ellipse, RadialSupport};
use crate::curve::proximity::{DEPTH, MAX_PIECES};
use crate::error::Result;
use crate::geom::axis2_placement::axes_are_orthonormal;
use crate::geom::extent1d::Extent1d;
use crate::geom::interval_vector::{cross, dot, norm, unit};
use crate::geom::tol::{coincidence_reach_3d, zone_reach_3d};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::surface::implicit::AnalyticSupport;

const OP_CLEAR: &str = "curve::contact::clear_of_surface";

/// Native geometry whose separation can be certified without a sampled approximation.
pub(crate) struct NativeSupport<'a> {
    geometry: Geometry<'a>,
    owner_zone: Option<f64>,
}

enum Geometry<'a> {
    Point(Point3),
    Ellipse(&'a Ellipse, RadialSupport),
    Hull(Vec<(Point3, f64)>),
}

impl<'a> NativeSupport<'a> {
    /// The fixed point of a native vertex.
    pub(crate) fn point(point: Point3) -> Self {
        Self {
            geometry: Geometry::Point(point),
            owner_zone: None,
        }
    }

    /// An analytic ellipse or a native positive-weight B-spline over its actual trim.
    pub(crate) fn curve(curve: &'a Curve, interval: &Extent1d) -> Option<Self> {
        if curve.dim() != 3 {
            return None;
        }
        let geometry = match curve.kind() {
            CurveKind::Ellipse(ellipse) => Geometry::Ellipse(ellipse, RadialSupport::curve(curve)?),
            CurveKind::BSpline(_) => {
                let hull = curve.hull_points_over(interval)?;
                if hull.is_empty()
                    || !hull.iter().all(|(p, e)| {
                        [p.x, p.y, p.z, *e].iter().all(|v| v.is_finite()) && *e >= 0.0
                    })
                {
                    return None;
                }
                Geometry::Hull(hull)
            }
            _ => return None,
        };
        Some(Self {
            geometry,
            owner_zone: curve.owner_zone_tol_3d(),
        })
    }

    /// A radial or projection lower bound proves the native supports farther apart
    /// than their coincidence reach. Unknown data and unsupported pairs give no proof.
    pub(crate) fn disjoint(&self, k: &Kernel, zone: f64, other: &Self, other_zone: f64) -> bool {
        let (Some(zone), Some(other_zone)) = (self.zone(zone), other.zone(other_zone)) else {
            return false;
        };
        if let (Some(a), Some(b)) = (self.radial(), other.radial()) {
            if a.disjoint(k, zone, b, other_zone) {
                return true;
            }
        }
        let normal = match (&self.geometry, &other.geometry) {
            (Geometry::Ellipse(ellipse, _), _) | (_, Geometry::Ellipse(ellipse, _)) => {
                Some(ellipse.position().z_axis())
            }
            (Geometry::Hull(hull), Geometry::Point(_))
            | (Geometry::Point(_), Geometry::Hull(hull)) => {
                let mut best = Vec3::ZERO;
                let mut largest = 0.0;
                for triple in hull.windows(3) {
                    let [(a, _), (b, _), (c, _)] = triple else {
                        continue;
                    };
                    let candidate = (*b - *a).cross(*c - *a);
                    let length = candidate.length();
                    if length.is_finite() && length > largest {
                        largest = length;
                        best = candidate;
                    }
                }
                best.unitize().ok()
            }
            _ => None,
        };
        let Some(normal) = normal else { return false };
        let Some(axis) = unit(xyz(normal)) else {
            return false;
        };
        let Some(origin) = self.origin() else {
            return false;
        };
        let (Some(a), Some(b)) = (self.project(origin, axis), other.project(origin, axis)) else {
            return false;
        };
        let gap = a - b;
        let size = self.size().max(other.size());
        gap.is_finite()
            && size.is_finite()
            && gap.mig() > coincidence_reach_3d(k, zone, other_zone, size)
    }

    /// The entire native boundary clears a foreign analytic surface's local band.
    /// Ellipse radial distances use bounded first and second harmonics of its angle.
    /// Other geometry gives no proof unless a plane separates its positive control hull.
    pub(crate) fn outside_surface(
        &self,
        k: &Kernel,
        zone: f64,
        support: &AnalyticSupport,
        surface_zone: f64,
    ) -> bool {
        let Some(zone) = self.zone(zone) else {
            return false;
        };
        if !surface_zone.is_finite() || surface_zone < 0.0 {
            return false;
        }
        let Some((origin, radius, axis)) = frame(support) else {
            return false;
        };
        let distance = if matches!(support, AnalyticSupport::Plane { .. }) {
            let Some(projected) = self.project(origin, axis) else {
                return false;
            };
            projected
        } else {
            let radial = |vector: [Ivl; 3]| {
                if matches!(support, AnalyticSupport::Cylinder { .. }) {
                    let along = dot(vector, axis);
                    let [x, y, z] = vector;
                    let [nx, ny, nz] = axis;
                    [x - nx * along, y - ny * along, z - nz * along]
                } else {
                    vector
                }
            };
            let delta = |point: Point3| {
                let [x, y, z] = xyz(point);
                let [ox, oy, oz] = xyz(origin);
                radial([x - ox, y - oy, z - oz])
            };
            let radial_distance = match &self.geometry {
                Geometry::Point(point) => norm(delta(*point)),
                Geometry::Ellipse(ellipse, _) => {
                    let position = ellipse.position();
                    let center = delta(position.origin());
                    let a =
                        radial(xyz(position.x_axis()).map(|v| v * Ivl::from(ellipse.x_radius())));
                    let b =
                        radial(xyz(position.y_axis()).map(|v| v * Ivl::from(ellipse.y_radius())));
                    let aa = dot(a, a);
                    let bb = dot(b, b);
                    let half = Ivl::from(0.5);
                    let mean = dot(center, center) + (aa + bb) * half;
                    let first = norm([
                        dot(center, a) * Ivl::from(2.0),
                        dot(center, b) * Ivl::from(2.0),
                        Ivl::from(0.0),
                    ]);
                    let second = norm([(aa - bb) * half, dot(a, b), Ivl::from(0.0)]);
                    let variation = first + second;
                    (mean + Ivl::new(-variation.hi, variation.hi)).sqrt()
                }
                Geometry::Hull(_) => return false,
            };
            radial_distance - Ivl::from(radius)
        };
        let size = self.size().max(origin.max_dimension()) + radius;
        distance.is_finite()
            && size.is_finite()
            && distance.mig() > coincidence_reach_3d(k, zone, surface_zone, size)
    }

    /// Proves that `curve` over `interval` has no point within the rounding of copies of a
    /// foreign plane, sphere or cylinder, by halving the interval until each piece's hull
    /// clears the surface; unsupported curves and surfaces and exhausted work prove nothing.
    ///
    /// # Errors
    /// The kernel's cancellation.
    pub(crate) fn clear_of_surface(
        k: &Kernel,
        curve: &Curve,
        interval: &Extent1d,
        support: &AnalyticSupport,
    ) -> Result<bool> {
        let Some((origin, radius, axis)) = frame(support) else {
            return Ok(false);
        };
        let plane = matches!(support, AnalyticSupport::Plane { .. });
        let cylinder = matches!(support, AnalyticSupport::Cylinder { .. });
        let [ox, oy, oz] = xyz(origin);
        let offset = |(point, error): (Point3, f64)| {
            let [x, y, z] = xyz(point);
            let e = Ivl::new(-error, error);
            let v = [x + e - ox, y + e - oy, z + e - oz];
            if cylinder {
                let along = dot(v, axis);
                let [vx, vy, vz] = v;
                let [nx, ny, nz] = axis;
                [vx - nx * along, vy - ny * along, vz - nz * along]
            } else {
                v
            }
        };
        let signed = |hull_point: (Point3, f64)| {
            let v = offset(hull_point);
            if plane {
                dot(v, axis)
            } else {
                norm(v) - Ivl::from(radius)
            }
        };
        let mut work = vec![(*interval, 0_usize)];
        let mut visits = 0;
        while let Some((piece, depth)) = work.pop() {
            k.check_cancelled(OP_CLEAR)?;
            visits += 1;
            if visits > MAX_PIECES {
                return Ok(false);
            }
            let Some(hull) = curve.piece_hull_points(&piece) else {
                return Ok(false);
            };
            let (Some(&first), Some(&last)) = (hull.first(), hull.last()) else {
                return Ok(false);
            };
            let size = hull
                .iter()
                .fold(0.0_f64, |m, (p, e)| m.max(p.max_dimension() + e))
                .max(origin.max_dimension())
                + radius;
            let margin = zone_reach_3d(0.0, size);
            if !margin.is_finite() {
                return Ok(false);
            }
            let (a, b) = (signed(first), signed(last));
            let above = |v: Ivl| v.lo > margin;
            let below = |v: Ivl| v.hi < -margin;
            if !(a.is_finite() && b.is_finite())
                || !(above(a) || below(a))
                || !(above(b) || below(b))
                || above(a) != above(b)
            {
                return Ok(false);
            }
            let clear = if plane {
                hull.iter().all(|&h| above(signed(h))) || hull.iter().all(|&h| below(signed(h)))
            } else {
                let vectors: Vec<[Ivl; 3]> = hull.iter().map(|&h| offset(h)).collect();
                let nearest = vectors
                    .iter()
                    .copied()
                    .min_by(|u, v| norm(*u).lo.total_cmp(&norm(*v).lo));
                let reach = round_up(radius + margin);
                nearest
                    .and_then(unit)
                    .is_some_and(|d| vectors.iter().all(|&v| dot(d, v).lo > reach))
                    || hull.iter().all(|&h| below(signed(h)))
            };
            if clear {
                continue;
            }
            let mid = piece.mid();
            if depth >= DEPTH || !(piece.min() < mid && mid < piece.max()) {
                return Ok(false);
            }
            for half in [
                Extent1d::from_min_max(piece.min(), mid),
                Extent1d::from_min_max(mid, piece.max()),
            ] {
                work.push((half, depth + 1));
            }
        }
        Ok(true)
    }

    /// Includes the actual owning curve's zone, abstaining on unknown numeric bounds.
    pub(crate) fn zone(&self, zone: f64) -> Option<f64> {
        Self::with_owner_zone(self.owner_zone, zone)
    }

    /// [`Self::zone`] of `curve`, without building its support.
    pub(crate) fn curve_zone(curve: &Curve, zone: f64) -> Option<f64> {
        Self::with_owner_zone(curve.owner_zone_tol_3d(), zone)
    }

    fn with_owner_zone(owner_zone: Option<f64>, zone: f64) -> Option<f64> {
        if !zone.is_finite() || zone < 0.0 || owner_zone.is_some_and(|z| !z.is_finite() || z < 0.0)
        {
            return None;
        }
        Some(zone.max(owner_zone.unwrap_or(zone)))
    }

    fn radial(&self) -> Option<RadialSupport> {
        match &self.geometry {
            Geometry::Point(point) => Some(RadialSupport::point(*point)),
            Geometry::Ellipse(_, radial) => Some(*radial),
            Geometry::Hull(_) => None,
        }
    }

    fn origin(&self) -> Option<Point3> {
        match &self.geometry {
            Geometry::Point(point) => Some(*point),
            Geometry::Ellipse(ellipse, _) => Some(ellipse.position().origin()),
            Geometry::Hull(hull) => hull.first().map(|(point, _)| *point),
        }
    }

    fn size(&self) -> f64 {
        match &self.geometry {
            Geometry::Point(point) => point.max_dimension(),
            Geometry::Ellipse(ellipse, _) => {
                ellipse.position().origin().max_dimension()
                    + ellipse.x_radius().abs().max(ellipse.y_radius().abs())
            }
            Geometry::Hull(hull) => hull
                .iter()
                .fold(0.0_f64, |m, (p, e)| m.max(p.max_dimension() + e)),
        }
    }

    /// Encloses `(point - origin) · axis` over the entire native support.
    pub(crate) fn project(&self, origin: Point3, axis: [Ivl; 3]) -> Option<Ivl> {
        let projection = |point: Point3, error: f64| {
            let [x, y, z] = xyz(point);
            let [ox, oy, oz] = xyz(origin);
            let e = Ivl::new(-error, error);
            dot([x + e - ox, y + e - oy, z + e - oz], axis)
        };
        let projected = match &self.geometry {
            Geometry::Point(point) => projection(*point, 0.0),
            Geometry::Ellipse(ellipse, _) => {
                let position = ellipse.position();
                let width = norm([
                    dot(xyz(position.x_axis()), axis) * Ivl::from(ellipse.x_radius()),
                    dot(xyz(position.y_axis()), axis) * Ivl::from(ellipse.y_radius()),
                    Ivl::from(0.0),
                ]);
                projection(position.origin(), 0.0) + Ivl::new(-width.hi, width.hi)
            }
            Geometry::Hull(hull) => {
                let mut points = hull.iter();
                let &(point, error) = points.next()?;
                points.fold(projection(point, error), |p, &(point, error)| {
                    p.hull(projection(point, error))
                })
            }
        };
        projected.is_finite().then_some(projected)
    }
}

/// A plane, sphere or cylinder's origin, radius (0 for a plane) and unit axis, when its
/// placement is orthonormal and finite.
fn frame(support: &AnalyticSupport) -> Option<(Point3, f64, [Ivl; 3])> {
    let (placement, radius) = match support {
        AnalyticSupport::Plane { placement, .. } => (placement, 0.0),
        AnalyticSupport::Sphere { placement, radius }
        | AnalyticSupport::Cylinder { placement, radius } => (placement, *radius),
        _ => return None,
    };
    let origin = placement.origin();
    let (x_axis, y_axis) = (placement.x_axis(), placement.y_axis());
    if !axes_are_orthonormal(x_axis, y_axis)
        || !radius.is_finite()
        || radius < 0.0
        || ![origin.x, origin.y, origin.z].iter().all(|v| v.is_finite())
    {
        return None;
    }
    Some((origin, radius, unit(cross(xyz(x_axis), xyz(y_axis)))?))
}

fn xyz(point: Point3) -> [Ivl; 3] {
    [Ivl::from(point.x), Ivl::from(point.y), Ivl::from(point.z)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::ellipse::EllipseOptions;
    use crate::geom::axis2_placement::Axis2Placement;

    fn upper_half(k: &Kernel) -> (Curve, Extent1d) {
        let domain = Extent1d::from_min_max(0.0, 360.0);
        let circle = Ellipse::new(
            k,
            Point3::new(30.0, 0.0, 0.0),
            Vec3::X,
            Vec3::Z,
            domain,
            8.0,
            8.0,
            &EllipseOptions::default(),
        )
        .unwrap();
        let curve = Curve::from(circle);
        let whole = curve.natural_interval();
        let half = Extent1d::from_min_max(whole.min(), whole.mid());
        (curve, half)
    }

    fn cylinder_at(x: f64, y: f64) -> AnalyticSupport {
        AnalyticSupport::Cylinder {
            placement: Axis2Placement::new(Point3::new(x, y, 0.0), Vec3::X, Vec3::Y),
            radius: 0.95,
        }
    }

    #[test]
    fn an_arc_is_clear_of_a_cylinder_that_passes_it_by_a_micron() {
        let k = Kernel::default();
        let (arc, interval) = upper_half(&k);
        let x = 37.988_123_118_605_57;
        let clear = |y: f64| {
            NativeSupport::clear_of_surface(&k, &arc, &interval, &cylinder_at(x, y)).unwrap()
        };
        assert!(clear(0.950_001_013_507_406_8));
        assert!(!clear(0.95));
        assert!(!clear(0.9499));
    }

    fn plane_at(z: f64) -> AnalyticSupport {
        AnalyticSupport::Plane {
            placement: Axis2Placement::new(Point3::new(0.0, 0.0, z), Vec3::X, Vec3::Y),
            uv_scale: crate::math::Vec2::new(1.0, 1.0),
            domain: crate::geom::extent2d::Extent2d::default(),
        }
    }

    fn clear_of(support: &AnalyticSupport) -> bool {
        let k = Kernel::default();
        let (arc, interval) = upper_half(&k);
        NativeSupport::clear_of_surface(&k, &arc, &interval, support).unwrap()
    }

    #[test]
    fn an_arc_is_clear_of_a_plane_it_does_not_reach() {
        assert!(clear_of(&plane_at(-1.0)));
        assert!(!clear_of(&plane_at(4.0)));
        assert!(clear_of(&plane_at(9.0)));
    }

    #[test]
    fn an_arc_is_clear_of_a_sphere_that_passes_it_by_a_micron() {
        let (sin, cos) = crate::math::det::sin_cos(40f64.to_radians());
        let sphere = |y: f64| AnalyticSupport::Sphere {
            placement: Axis2Placement::new(
                Point3::new(30.0 + 8.0 * cos, y, 8.0 * sin),
                Vec3::X,
                Vec3::Y,
            ),
            radius: 0.95,
        };
        assert!(clear_of(&sphere(0.950_001_013_507_406_8)));
        assert!(!clear_of(&sphere(0.95)));
        assert!(!clear_of(&sphere(0.9499)));
    }

    #[test]
    fn an_arc_inside_a_cylinder_is_clear_of_it_and_one_it_crosses_is_not() {
        let about_the_centre = |radius: f64| AnalyticSupport::Cylinder {
            placement: Axis2Placement::new(Point3::new(30.0, 0.0, 0.0), Vec3::X, Vec3::Y),
            radius,
        };
        assert!(clear_of(&about_the_centre(20.0)));
        assert!(!clear_of(&about_the_centre(4.0)));
    }
}
