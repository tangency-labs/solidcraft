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
use crate::nurbs::math::NOZ;
use crate::nurbs::nurbs_crv::crv_piece_hull_points;
use crate::surface::implicit::AnalyticSupport;

const OP_CLEAR: &str = "curve::contact::clear_of_surface";
const OP_TRIM: &str = "curve::contact::trim_inside";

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
        let size = self.size().max(other.size());
        if !size.is_finite() {
            return false;
        }
        let reach = coincidence_reach_3d(k, zone, other_zone, size);
        // A control hull is projected last, against the other side's whole projection,
        // and stops at the first prefix of its points that already leaves the gap within
        // `reach`: the whole hull only widens the gap (see `project_while_clear`).
        let projections = match (&self.geometry, &other.geometry) {
            (_, Geometry::Hull(hull)) => self.project(origin, axis).and_then(|a| {
                let b = project_while_clear(hull, origin, axis, reach, |b| (a, b))?;
                Some((a, b))
            }),
            (Geometry::Hull(hull), _) => other.project(origin, axis).and_then(|b| {
                let a = project_while_clear(hull, origin, axis, reach, |a| (a, b))?;
                Some((a, b))
            }),
            _ => self.project(origin, axis).zip(other.project(origin, axis)),
        };
        let Some((a, b)) = projections else {
            return false;
        };
        let gap = a - b;
        gap.is_finite() && gap.mig() > reach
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
    /// clears the surface by that much; unsupported curves and surfaces and exhausted work
    /// prove nothing.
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
            let margin = round_up(zone_reach_3d(0.0, size));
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
        let projection = |point: Point3, error: f64| projection_of(point, error, origin, axis);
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

/// Proves coordinate `axis` (0 for u, 1 for v) of the UV curve `trim` over `interval`
/// strictly between `low` and `high` by more than the rounding of those bounds, halving the
/// interval until each piece's control hull clears both; a curve that is no 2D B-spline,
/// unknown bounds and exhausted work prove nothing.
///
/// # Errors
/// The kernel's cancellation.
pub(crate) fn trim_inside(
    k: &Kernel,
    trim: &Curve,
    interval: &Extent1d,
    axis: usize,
    low: f64,
    high: f64,
) -> Result<bool> {
    let CurveKind::BSpline(spline) = trim.kind() else {
        return Ok(false);
    };
    let Ok(nurb) = spline.nurb_ref() else {
        return Ok(false);
    };
    if trim.dim() != 2 || axis > 1 || !(low.is_finite() && high.is_finite() && low < high) {
        return Ok(false);
    }
    // the hull of a 2D curve is read in the plane z = 0
    let mut flat = nurb.clone();
    for c in flat.cpts_mut() {
        if c.z == NOZ {
            c.z = 0.0;
        }
    }
    let rounding = round_up(4.0 * f64::EPSILON * low.abs().max(high.abs()));
    let (above, below) = (
        (Ivl::from(low) + Ivl::from(rounding)).hi,
        (Ivl::from(high) - Ivl::from(rounding)).lo,
    );
    let inside = |&(point, error): &(Vec3, f64)| {
        let c = Ivl::from(if axis == 0 { point.x } else { point.y }) + Ivl::new(-error, error);
        c.lo > above && c.hi < below
    };
    let mut work = vec![(*interval, 0_usize)];
    let mut visits = 0;
    while let Some((piece, depth)) = work.pop() {
        k.check_cancelled(OP_TRIM)?;
        visits += 1;
        if visits > MAX_PIECES {
            return Ok(false);
        }
        let Some(hull) = crv_piece_hull_points(&flat, &piece) else {
            return Ok(false);
        };
        let (Some(first), Some(last)) = (hull.first(), hull.last()) else {
            return Ok(false);
        };
        if !(inside(first) && inside(last)) {
            return Ok(false);
        }
        if hull.iter().all(inside) {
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

/// Encloses `(point - origin) · axis` for a point known to within `error` per coordinate.
fn projection_of(point: Point3, error: f64, origin: Point3, axis: [Ivl; 3]) -> Ivl {
    let [x, y, z] = xyz(point);
    let [ox, oy, oz] = xyz(origin);
    let e = Ivl::new(-error, error);
    dot([x + e - ox, y + e - oy, z + e - oz], axis)
}

/// [`NativeSupport::project`] of a control hull, the same fold, or `None` as soon as a
/// prefix of its points proves the pair's gap within `reach` (`pair` places the hull's
/// projection in `(a, b)`, the gap being `a - b`).
///
/// Soundness of the early `None`: the whole hull's projection holds every prefix's, so
/// `a.lo - b.hi` only falls and `a.hi - b.lo` only rises as points are added, and the
/// rounded subtraction is monotone. The gap's ends are those differences moved outward
/// (`Ivl::sub`), so once a prefix has `a.lo - b.hi <= reach` and `a.hi - b.lo >= -reach`
/// (in floating point), the final gap has `lo <= reach` and `hi >= -reach`: its least
/// magnitude is at most `reach` (for `reach >= 0`) and the pair is not proved apart, the
/// answer the whole fold gives. A non-finite prefix makes the whole fold non-finite.
fn project_while_clear(
    hull: &[(Point3, f64)],
    origin: Point3,
    axis: [Ivl; 3],
    reach: f64,
    pair: impl Fn(Ivl) -> (Ivl, Ivl),
) -> Option<Ivl> {
    let mut points = hull.iter();
    let &(point, error) = points.next()?;
    let mut projected = projection_of(point, error, origin, axis);
    // a NaN or negative reach never stops early (a least magnitude is never below it)
    let stops = reach >= 0.0;
    let (mut low_within, mut high_within) = (false, false);
    for &(point, error) in points {
        if stops {
            let (a, b) = pair(projected);
            low_within |= a.lo - b.hi <= reach;
            high_within |= a.hi - b.lo >= -reach;
            if low_within && high_within {
                return None;
            }
        }
        projected = projected.hull(projection_of(point, error, origin, axis));
    }
    projected.is_finite().then_some(projected)
}

fn xyz(point: Point3) -> [Ivl; 3] {
    [Ivl::from(point.x), Ivl::from(point.y), Ivl::from(point.z)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::ellipse::EllipseOptions;
    use crate::geom::axis2_placement::Axis2Placement;
    use std::f64::consts::TAU;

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

    /// A cubic UV trim of `spans` unit spans, each `u` control values in turn (shared ends),
    /// `v` rising through them.
    fn trim(spans: usize, u: [f64; 4]) -> Curve {
        let mut ctrl = vec![Point3::new(u[0], 0.0, 0.0)];
        for span in 0..spans {
            for (i, &value) in u.iter().enumerate().skip(1) {
                ctrl.push(Point3::new(value, (span * 3 + i) as f64, 0.0));
            }
        }
        let knots: Vec<f64> = (0..=spans).map(|i| i as f64).collect();
        let mut curves = Vec::new();
        crate::intersect::surface_intersector::p1::flush_crv(2, &ctrl, &knots, &mut curves)
            .unwrap();
        curves.pop().unwrap()
    }

    fn inside(trim: &Curve) -> bool {
        let k = Kernel::default();
        trim_inside(&k, trim, &trim.natural_interval(), 0, 0.0, TAU).unwrap()
    }

    /// `g + a (t - 1/2)²` over a unit span as a cubic's control values: its hull dips below
    /// the curve's least value `g` by `a / 3` there.
    fn bowl(g: f64, a: f64) -> [f64; 4] {
        [g + a / 4.0, g - a / 12.0, g - a / 12.0, g + a / 4.0]
    }

    #[test]
    fn a_trim_half_a_nanometre_inside_the_seam_is_proved_inside() {
        assert!(inside(&trim(1, bowl(5e-10, 0.1))));
        assert!(!inside(&trim(1, bowl(-5e-10, 0.1))));
        assert!(inside(&trim(1, bowl(5e-10, 0.1).map(|u| TAU - u))));
        assert!(!inside(&trim(1, bowl(-5e-10, 0.1).map(|u| TAU - u))));
    }

    #[test]
    fn a_trim_inside_at_its_knots_that_dips_past_the_seam_between_them_is_not() {
        let a = 0.1;
        let b = (-8e-12 - a / 2.0) / 6.0;
        assert!(!inside(&trim(1, [a / 4.0, b, b, a / 4.0])));
    }

    #[test]
    fn a_trim_with_a_knot_on_the_seam_is_not_inside() {
        assert!(!inside(&trim(1, [0.0, 0.1, 0.1, 0.1])));
        assert!(!inside(&trim(1, [0.1, 0.1, 0.1, TAU])));
    }

    #[test]
    fn a_trim_that_needs_more_pieces_than_the_proof_may_take_is_not_proved() {
        assert!(inside(&trim(8, bowl(1e-3, 0.1))));
        assert!(!inside(&trim(MAX_PIECES / 2, bowl(1e-3, 0.1))));
    }

    #[test]
    fn a_curve_that_is_no_uv_b_spline_or_bounds_out_of_order_prove_nothing() {
        let k = Kernel::default();
        let (arc, interval) = upper_half(&k);
        assert!(!trim_inside(&k, &arc, &interval, 0, -100.0, 100.0).unwrap());
        let t = trim(1, bowl(1.0, 0.1));
        assert!(inside(&t));
        assert!(!trim_inside(&k, &t, &t.natural_interval(), 0, TAU, 0.0).unwrap());
    }

    /// The projection test as it read before the hull stopped early: both whole
    /// projections, then the gap.
    fn whole_fold_disjoint(k: &Kernel, a: &NativeSupport<'_>, b: &NativeSupport<'_>) -> bool {
        let ((Geometry::Hull(hull), _) | (_, Geometry::Hull(hull))) = (&a.geometry, &b.geometry)
        else {
            unreachable!()
        };
        let mut best = Vec3::ZERO;
        let mut largest = 0.0;
        for triple in hull.windows(3) {
            let [(p, _), (q, _), (r, _)] = triple else {
                continue;
            };
            let candidate = (*q - *p).cross(*r - *p);
            let length = candidate.length();
            if length.is_finite() && length > largest {
                largest = length;
                best = candidate;
            }
        }
        let Some(axis) = best.unitize().ok().and_then(|n| unit(xyz(n))) else {
            return false;
        };
        let origin = a.origin().unwrap();
        let (Some(pa), Some(pb)) = (a.project(origin, axis), b.project(origin, axis)) else {
            return false;
        };
        let gap = pa - pb;
        let size = a.size().max(b.size());
        gap.is_finite() && size.is_finite() && gap.mig() > coincidence_reach_3d(k, 0.0, 0.0, size)
    }

    #[allow(clippy::cast_precision_loss)]
    fn fraction(state: u64) -> f64 {
        (state >> 11) as f64 / (1_u64 << 53) as f64
    }

    #[test]
    fn a_hull_stopped_early_answers_as_its_whole_projection() {
        let k = Kernel::default();
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            fraction(state)
        };
        let (mut apart, mut near) = (0, 0);
        for case in 0..4000 {
            let count = 3 + case % 9;
            // a roughly planar hull (the normal comes from its triples) at a height
            // from far below to through the point
            let height = (next() - 0.7) * 2e-6 * f64::from(1 << (case % 12));
            let hull: Vec<(Point3, f64)> = (0..count)
                .map(|_| {
                    let p = Point3::new(next() * 10.0, next() * 10.0, height + next() * 1e-7);
                    (p, next() * 1e-8)
                })
                .collect();
            let point = NativeSupport::point(Point3::new(next() * 10.0, next() * 10.0, 0.0));
            let support = NativeSupport {
                geometry: Geometry::Hull(hull),
                owner_zone: None,
            };
            let expected = whole_fold_disjoint(&k, &point, &support);
            assert_eq!(
                point.disjoint(&k, 0.0, &support, 0.0),
                expected,
                "case {case}"
            );
            assert_eq!(
                support.disjoint(&k, 0.0, &point, 0.0),
                whole_fold_disjoint(&k, &support, &point),
                "case {case} reversed"
            );
            if expected {
                apart += 1;
            } else {
                near += 1;
            }
        }
        assert!(apart > 500 && near > 500, "apart {apart}, near {near}");
    }
}
