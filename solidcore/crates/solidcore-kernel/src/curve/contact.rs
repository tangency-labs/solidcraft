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

use crate::blend::fillet_section::interval::Ivl;
use crate::curve::curve::{Curve, CurveKind};
use crate::curve::ellipse::{Ellipse, RadialSupport};
use crate::geom::axis2_placement::axes_are_orthonormal;
use crate::geom::extent1d::Extent1d;
use crate::geom::interval_vector::{cross, dot, norm, unit};
use crate::geom::tol::coincidence_reach_3d;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::surface::implicit::AnalyticSupport;

/// Native geometry whose separation can be certified without a sampled approximation.
pub(crate) struct NativeSupport<'a> {
    geometry: Geometry<'a>,
    owner_zone: Option<f64>,
}

enum Geometry<'a> {
    Point(Point3),
    Ellipse(&'a Ellipse, RadialSupport),
    Hull(Vec<(Point3, f64)>),
    /// A support introduced for resolving near touches; main did not use this proof.
    NearHull(Vec<(Point3, f64)>),
}

impl<'a> NativeSupport<'a> {
    /// The fixed point of a native vertex.
    pub(crate) fn point(point: Point3) -> Self {
        Self {
            geometry: Geometry::Point(point),
            owner_zone: None,
        }
    }

    /// An analytic ellipse, or a hyperbola or a native positive-weight B-spline over its
    /// actual trim.
    pub(crate) fn curve(curve: &'a Curve, interval: &Extent1d) -> Option<Self> {
        if curve.dim() != 3 {
            return None;
        }
        let geometry = match curve.kind() {
            CurveKind::Ellipse(ellipse) => Geometry::Ellipse(ellipse, RadialSupport::curve(curve)?),
            // (a hyperbola is evaluated through its rational B-spline, so it lies in the hull
            // of that one's control points)
            CurveKind::BSpline(_) | CurveKind::Hyperbola(_) => {
                let hull = match curve.kind() {
                    CurveKind::Hyperbola(h) => h.base().hull_points_over(interval)?,
                    _ => curve.hull_points_over(interval)?,
                };
                if hull.is_empty()
                    || !hull.iter().all(|(p, e)| {
                        [p.x, p.y, p.z, *e].iter().all(|v| v.is_finite()) && *e >= 0.0
                    })
                {
                    return None;
                }
                if matches!(curve.kind(), CurveKind::Hyperbola(_)) {
                    Geometry::NearHull(hull)
                } else {
                    Geometry::Hull(hull)
                }
            }
            _ => return None,
        };
        Some(Self {
            geometry,
            owner_zone: curve.owner_zone_tol_3d(),
        })
    }

    /// [`Self::curve`], and a straight line by the two ends of its trim: for a curve tested
    /// against a rim's marker vertex and the whole rim
    /// (`intersect::point_class::PeriodicTrimWitness`), so that a line proved clear of the
    /// rim is not held to it by the vertex where the rim's parameter starts (#37653).
    pub(crate) fn straight_or_curve(curve: &'a Curve, interval: &Extent1d) -> Option<Self> {
        if curve.dim() != 3 || !matches!(curve.kind(), CurveKind::Line(_)) {
            return Self::curve(curve, interval);
        }
        let hull = curve.hull_points_over(interval)?;
        if hull.len() != 2
            || !hull
                .iter()
                .all(|(p, e)| [p.x, p.y, p.z, *e].iter().all(|v| v.is_finite()) && *e >= 0.0)
        {
            return None;
        }
        Some(Self {
            geometry: Geometry::NearHull(hull),
            owner_zone: curve.owner_zone_tol_3d(),
        })
    }

    /// The direction from this straight line square across to `point`; `None` for any other
    /// geometry, or a point on the line.
    fn across_to(&self, point: Point3) -> Option<Vec3> {
        let (Geometry::Hull(hull) | Geometry::NearHull(hull)) = &self.geometry else {
            return None;
        };
        let [(a, _), (b, _)] = hull.as_slice() else {
            return None;
        };
        let along = (*b - *a).unitize().ok()?;
        let to = point - *a;
        (to - along * to.dot(along)).unitize().ok()
    }

    /// Whether this support may settle a material contact in the current operation.
    /// The first run keeps main's unsupported line and hyperbola cases unchanged.
    pub(crate) fn material_contact(&self, k: &Kernel) -> bool {
        !matches!(self.geometry, Geometry::NearHull(_)) || k.near_touches.resolve()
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
        // the way square across a line to the other's centre, where one of them is a line
        let across = other
            .origin()
            .and_then(|o| self.across_to(o))
            .or_else(|| self.origin().and_then(|o| other.across_to(o)));
        if across.is_some_and(|n| self.separated_along(k, zone, other, other_zone, n))
            && k.near_touches.resolve()
        {
            return true;
        }
        let normal = match (&self.geometry, &other.geometry) {
            (Geometry::Ellipse(ellipse, _), _) | (_, Geometry::Ellipse(ellipse, _)) => {
                Some(ellipse.position().z_axis())
            }
            (Geometry::Hull(hull) | Geometry::NearHull(hull), Geometry::Point(_))
            | (Geometry::Point(_), Geometry::Hull(hull) | Geometry::NearHull(hull)) => {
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
        normal.is_some_and(|n| self.separated_along(k, zone, other, other_zone, n))
            && self.material_contact(k)
            && other.material_contact(k)
    }

    /// Whether the projections onto the direction `normal` are farther apart than the
    /// supports' coincidence reach at the zones `zone` and `other_zone`.
    fn separated_along(
        &self,
        k: &Kernel,
        zone: f64,
        other: &Self,
        other_zone: f64,
        normal: Vec3,
    ) -> bool {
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
            (_, Geometry::Hull(hull) | Geometry::NearHull(hull)) => {
                self.project(origin, axis).and_then(|a| {
                    let b = project_while_clear(hull, origin, axis, reach, |b| (a, b))?;
                    Some((a, b))
                })
            }
            (Geometry::Hull(hull) | Geometry::NearHull(hull), _) => {
                other.project(origin, axis).and_then(|b| {
                    let a = project_while_clear(hull, origin, axis, reach, |a| (a, b))?;
                    Some((a, b))
                })
            }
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
        let (placement, radius) = match support {
            AnalyticSupport::Plane { placement, .. } => (placement, 0.0),
            AnalyticSupport::Sphere { placement, radius }
            | AnalyticSupport::Cylinder { placement, radius } => (placement, *radius),
            _ => return false,
        };
        let origin = placement.origin();
        let (x_axis, y_axis) = (placement.x_axis(), placement.y_axis());
        if !axes_are_orthonormal(x_axis, y_axis)
            || !radius.is_finite()
            || radius < 0.0
            || ![origin.x, origin.y, origin.z].iter().all(|v| v.is_finite())
        {
            return false;
        }
        let Some(axis) = unit(cross(xyz(x_axis), xyz(y_axis))) else {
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
                Geometry::Hull(_) | Geometry::NearHull(_) => return false,
            };
            radial_distance - Ivl::from(radius)
        };
        let size = self.size().max(origin.max_dimension()) + radius;
        distance.is_finite()
            && size.is_finite()
            && distance.mig() > coincidence_reach_3d(k, zone, surface_zone, size)
            && self.material_contact(k)
    }

    /// Includes the actual owning curve's zone, abstaining on unknown numeric bounds.
    pub(crate) fn zone(&self, zone: f64) -> Option<f64> {
        if !zone.is_finite()
            || zone < 0.0
            || self.owner_zone.is_some_and(|z| !z.is_finite() || z < 0.0)
        {
            return None;
        }
        Some(zone.max(self.owner_zone.unwrap_or(zone)))
    }

    fn radial(&self) -> Option<RadialSupport> {
        match &self.geometry {
            Geometry::Point(point) => Some(RadialSupport::point(*point)),
            Geometry::Ellipse(_, radial) => Some(*radial),
            Geometry::Hull(_) | Geometry::NearHull(_) => None,
        }
    }

    fn origin(&self) -> Option<Point3> {
        match &self.geometry {
            Geometry::Point(point) => Some(*point),
            Geometry::Ellipse(ellipse, _) => Some(ellipse.position().origin()),
            Geometry::Hull(hull) | Geometry::NearHull(hull) => {
                hull.first().map(|(point, _)| *point)
            }
        }
    }

    fn size(&self) -> f64 {
        match &self.geometry {
            Geometry::Point(point) => point.max_dimension(),
            Geometry::Ellipse(ellipse, _) => {
                ellipse.position().origin().max_dimension()
                    + ellipse.x_radius().abs().max(ellipse.y_radius().abs())
            }
            Geometry::Hull(hull) | Geometry::NearHull(hull) => hull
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
            Geometry::Hull(hull) | Geometry::NearHull(hull) => {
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

    /// #37653: the branch a cone of 60 degrees leaves on a flat `gap` outside its rim,
    /// against the point the rim starts at, square across from the branch's vertex. The flat
    /// is the plane of the branch, so the two are proved apart where the gap is over the
    /// coincidence reach of two zones of 1e-5 (1e-5), and only there.
    #[test]
    fn a_hyperbola_is_proved_clear_of_a_point_beside_its_plane() {
        let k = Kernel::default();
        let slope = crate::math::det::tan(crate::math::PI / 3.0);
        for (gap, apart) in [
            (4.25e-6, false),
            (0.9e-5, false),
            (1.05e-5, true),
            (1.9e-5, true),
        ] {
            let d = 5.0 + gap;
            let interval = Extent1d::from_min_max(-1.0, 1.0);
            let branch = Curve::from(crate::curve::hyperbola::Hyperbola::new(
                Point3::new(d, 0.0, -5.0 / slope),
                Vec3::Z,
                Vec3::Y,
                interval,
                d / slope,
                d,
                3,
            ));
            let support = NativeSupport::curve(&branch, &interval).unwrap();
            let start = NativeSupport::point(Point3::new(5.0, 0.0, 0.0));
            assert_eq!(support.disjoint(&k, 1e-5, &start, 1e-5), apart, "gap {gap}");
        }
    }
}
