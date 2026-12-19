//! Signed travel along a directed axis, in an oblique plane and about a pivot.
//! The caller supplies its closest-line query. No topology or camera is needed.
//! Directions are normalised once when acquiring a constraint. Samples and
//! datum positions use one coordinate system throughout the sequence.

use crate::{affine, frame, plane_geom::PlaneGeom, vector};
use cad_values::Plane;
use std::f64::consts::TAU;

/// A point or direction.
pub type Triple = [f64; 3];

/// Parameters of the closest points of two lines, each given by origin and
/// direction. Parallel or degenerate lines must return `None`.
pub type Closest = fn(Triple, Triple, Triple, Triple) -> Option<(f64, f64)>;

/// A point, or a forward ray with a direction of any positive length.
#[derive(Clone, Copy, Debug)]
pub enum Sample {
    /// A position in space.
    Point(Triple),
    /// A half-line.
    Ray {
        /// The endpoint of the ray.
        origin: Triple,
        /// The direction from the endpoint.
        direction: Triple,
    },
}

fn finite(p: Triple) -> bool {
    p.into_iter().all(f64::is_finite)
}

impl Sample {
    /// Whether all coordinates of this sample are finite.
    pub fn is_finite(self) -> bool {
        match self {
            Self::Point(p) => finite(p),
            Self::Ray { origin, direction } => finite(origin) && finite(direction),
        }
    }

    fn along(self, origin: Triple, axis: Triple, closest: Closest) -> Option<f64> {
        let offset = match self {
            Self::Point(p) => vector::distance_along(p, origin, axis),
            Self::Ray {
                origin: eye,
                direction,
            } => {
                let ray = affine::directed_unit(direction)?;
                if !finite(eye) || affine::directions_parallel(axis, ray, affine::PARALLEL_ANGLE) {
                    return None;
                }
                let (offset, depth) = closest(origin, axis, eye, ray)?;
                (depth.is_finite() && depth >= 0.0).then_some(offset)?
            }
        };
        offset.is_finite().then_some(offset)
    }

    // A point may be off the plane. Both the closest-line and radial solves
    // discard its normal component. A ray must meet the plane in front.
    fn on_plane(self, origin: Triple, normal: Triple) -> Option<Triple> {
        let point = match self {
            Self::Point(p) => p,
            Self::Ray {
                origin: eye,
                direction,
            } => {
                let ray = affine::directed_unit(direction)?;
                if !finite(eye) || vector::dot(ray, normal).abs() <= frame::DIRECTION_EPS {
                    return None;
                }
                let plane = Plane::from_normal(origin.into(), normal)?;
                let hit = plane.intersect_ray(eye.into(), ray.into())?.into();
                let depth = vector::distance_along(hit, eye, ray);
                (depth.is_finite() && depth >= 0.0).then_some(hit)?
            }
        };
        finite(point).then_some(point)
    }

    fn offsets(
        self,
        origin: Triple,
        [u, v]: [Triple; 2],
        normal: Triple,
        closest: Closest,
    ) -> Option<[f64; 2]> {
        // Closest points on O + a*u and P - b*v give both coefficients of
        // P's projection. Even for a skew basis these are independent.
        let point = self.on_plane(origin, normal)?;
        let (a, b) = closest(origin, u, point, vector::scaled(v, -1.0))?;
        (a.is_finite() && b.is_finite()).then_some([a, b])
    }

    /// Distance from a turn axis in the plane through its pivot, without
    /// advancing the winding when the caller rejects a small radius.
    pub fn turn_radius(self, pivot: Triple, axis: Triple) -> Option<f64> {
        let axis = affine::directed_unit(axis)?;
        let point = self.on_plane(pivot, axis)?;
        let length = vector::length(vector::cross(axis, vector::sub(point, pivot)));
        length.is_finite().then_some(length)
    }

    fn radial(self, pivot: Triple, axis: Triple) -> Option<Triple> {
        let p = self.on_plane(pivot, axis)?;
        // Remove axial travel before normalising. A large displacement
        // parallel to the axis must not shrink a valid in-plane radius.
        let offset = vector::sub(p, pivot);
        let tangent = vector::cross(axis, offset);
        // Normalising an oblique axis can leave a residual even at a point
        // exactly on it. Bound cancellation separately in each determinant:
        // a long axial component alone says nothing about the radial error.
        let [a, b, c] = axis.map(f64::abs);
        let [x, y, z] = offset.map(f64::abs);
        let scales = [b * z + c * y, c * x + a * z, a * y + b * x];
        if !tangent
            .into_iter()
            .zip(scales)
            .any(|(value, scale)| value.abs() > 4. * f64::EPSILON * scale)
        {
            return None;
        }
        affine::directed_unit(vector::cross(tangent, axis))
    }
}

/// A directed axis and initial coordinate.
#[derive(Clone, Debug)]
pub struct Axis {
    origin: Triple,
    direction: Triple,
    start: f64,
    closest: Closest,
}

impl Axis {
    /// Acquire a signed coordinate without reversing the supplied direction.
    pub fn new(
        origin: Triple,
        direction: Triple,
        initial: Sample,
        closest: Closest,
    ) -> Option<Self> {
        let axis = affine::directed_unit(direction)?;
        let start = initial.along(finite(origin).then_some(origin)?, axis, closest)?;
        Some(Self {
            origin,
            direction: axis,
            start,
            closest,
        })
    }

    /// Signed distance from the initial coordinate.
    pub fn travel(&self, sample: Sample) -> Option<f64> {
        let distance = sample.along(self.origin, self.direction, self.closest)? - self.start;
        distance.is_finite().then_some(distance)
    }
}

/// A plane carrying two independent unit directions, possibly oblique.
#[derive(Clone, Debug)]
pub struct Pair {
    origin: Triple,
    axes: [Triple; 2],
    normal: Triple,
    start: [f64; 2],
    closest: Closest,
}

impl Pair {
    /// Acquire the initial coordinates. Only the normal is taken from the
    /// orthonormal frame. Both original directions are retained.
    pub fn new(
        origin: Triple,
        [u, v]: [Triple; 2],
        initial: Sample,
        closest: Closest,
    ) -> Option<Self> {
        let (u, v) = (affine::directed_unit(u)?, affine::directed_unit(v)?);
        let [_, _, normal] = frame::frame(u, v)?;
        let axes = [u, v];
        let start = initial.offsets(finite(origin).then_some(origin)?, axes, normal, closest)?;
        Some(Self {
            origin,
            axes,
            normal,
            start,
            closest,
        })
    }

    /// Both signed offsets from the initial sample.
    pub fn travel(&self, sample: Sample) -> Option<[f64; 2]> {
        let [a, b] = sample.offsets(self.origin, self.axes, self.normal, self.closest)?;
        let [x, y] = self.start;
        let delta = [a - x, b - y];
        delta.into_iter().all(f64::is_finite).then_some(delta)
    }
}

/// Successive signed angles in a plane normal to a fixed axis.
#[derive(Clone, Debug)]
pub struct Turn {
    pivot: Triple,
    axis: Triple,
    start: Triple,
    previous: Triple,
    radians: f64,
}

impl Turn {
    /// Acquire the initial radius. A point on the axis has no angular position.
    pub fn new(pivot: Triple, direction: Triple, initial: Sample) -> Option<Self> {
        let axis = affine::directed_unit(direction)?;
        let previous = initial.radial(finite(pivot).then_some(pivot)?, axis)?;
        Some(Self {
            pivot,
            axis,
            start: previous,
            previous,
            radians: 0.0,
        })
    }

    /// A return to the original radius before winding around the axis.
    /// Compare the radii, since summing many small steps can leave a
    /// residual even after the pointer returns to the exact grab.
    pub fn at_start(&self) -> bool {
        self.previous == self.start && self.radians.abs() < std::f64::consts::PI
    }

    /// The next state and total travel in radians, before any rounding.
    /// Each step must be below half a revolution for unambiguous winding.
    /// An exact half-turn is positive, as in [`vector::signed_unit_angle`].
    pub fn advance(&self, sample: Sample) -> Option<(Self, f64)> {
        let previous = sample.radial(self.pivot, self.axis)?;
        // Unlike a static angle, a winding needs the sign of every
        // nonzero sine near the antipode. Only an exact half turn ties.
        let sine = vector::dot(self.axis, vector::cross(self.previous, previous));
        let cosine = vector::dot(self.previous, previous);
        let step = if sine == 0. && cosine < 0. {
            std::f64::consts::PI
        } else {
            crate::det::atan2(sine, cosine)
        };
        let radians = self.radians + step;
        radians.is_finite().then_some((
            Self {
                previous,
                radians,
                ..*self
            },
            radians,
        ))
    }
}

/// Round to multiples of a positive step. Beyond 2^52 adjacent integer
/// increments cannot reliably be distinguished.
pub fn quantise(value: f64, step: f64) -> Option<f64> {
    if !step.is_finite() || step <= 0.0 {
        return None;
    }
    let count = value / step;
    let rounded = count.round() * step;
    (count.abs() <= 4_503_599_627_370_496.0 && rounded.is_finite()).then_some(rounded)
}

/// Relation between the field length and a visible endpoint. A symmetric
/// total advances the endpoint by half the input. The datum for an offset
/// is displaced from the plane where the absolute grid starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpanMap {
    scale: f64,
    baseline: f64,
}

impl SpanMap {
    /// Require a finite grid baseline and a positive display scale.
    pub fn new(scale: f64, baseline: f64) -> Option<Self> {
        (scale.is_finite() && scale > 0. && baseline.is_finite())
            .then_some(Self { scale, baseline })
    }

    /// Distance from the operation datum, for projecting and grabbing.
    pub fn display(self, field: f64) -> Option<f64> {
        let v = field * self.scale;
        v.is_finite().then_some(v)
    }

    /// Distance from the grid origin, for face stops and absolute snapping.
    pub fn endpoint(self, field: f64) -> Option<f64> {
        let v = self.display(field)? + self.baseline;
        v.is_finite().then_some(v)
    }

    /// Apply displacement without adding and subtracting a distant datum.
    pub fn moved(self, start: f64, travel: f64) -> Option<f64> {
        let field = start + travel / self.scale;
        self.display(field)?;
        Some(field)
    }

    /// Convert a snapped endpoint back into the authored field length.
    pub fn field(self, endpoint: f64) -> Option<f64> {
        let field = (endpoint - self.baseline) / self.scale;
        field.is_finite().then_some(field)
    }
}

/// Nearest whole step within the inclusive limits. Clamping to a partial
/// step would let the displayed rounded value cross a physical limit.
pub fn quantise_bounded(value: f64, step: f64, min: Option<f64>, max: Option<f64>) -> Option<f64> {
    let snapped = quantise(value, step)?;
    if min.is_some_and(|v| !v.is_finite()) || max.is_some_and(|v| !v.is_finite()) {
        return None;
    }
    let count = if let Some(lo) = min
        && snapped < lo
    {
        // The reconstructed tick may round just outside the interval.
        let tick = (lo / step).ceil();
        let adjacent = (tick - 1.) * step;
        let point = tick * step;
        if adjacent >= lo {
            tick - 1.
        } else if point < lo {
            tick + 1.
        } else {
            tick
        }
    } else if let Some(hi) = max
        && snapped > hi
    {
        let tick = (hi / step).floor();
        let adjacent = (tick + 1.) * step;
        let point = tick * step;
        if adjacent <= hi {
            tick + 1.
        } else if point > hi {
            tick - 1.
        } else {
            tick
        }
    } else {
        return Some(snapped);
    };
    // Dividing the selected tick by step again can cross a half-integer.
    let result = count * step;
    if count.abs() > 4_503_599_627_370_496.0 || !result.is_finite() {
        return None;
    }
    (min.is_none_or(|lo| result >= lo) && max.is_none_or(|hi| result <= hi)).then_some(result)
}

/// Quantisation of a scalar coordinate. All quantities use the same units.
#[derive(Clone, Copy, Debug)]
pub enum Snap<'a> {
    /// Keep the full displacement.
    Free,
    /// Round displacement from the start, preserving an off-grid initial value.
    Step(f64),
    /// Prefer the nearest absolute coordinate within the tolerance.
    Targets {
        /// Finite coordinates in priority order for ties.
        values: &'a [f64],
        /// Inclusive maximum distance.
        tolerance: f64,
    },
}

/// Select the canonical revolution for an orientation. An upper-only limit
/// anchors the end of the revolution, so negative angles remain representable.
pub fn orientation_base(min: Option<f64>, max: Option<f64>) -> f64 {
    min.or_else(|| max.map(|end| end - TAU)).unwrap_or(0.0)
}

impl Snap<'_> {
    /// Absolute coordinate after travel. For a periodic angle in radians,
    /// `wrap_from` is the lower endpoint of a half-open interval of length τ.
    /// Rank targets in that interval but preserve their authored representation.
    /// A target miss with zero travel preserves the original coordinate.
    pub fn apply(self, start: f64, travel: f64, wrap_from: Option<f64>) -> Option<f64> {
        let wrap = |value: f64| {
            let v = match wrap_from {
                Some(base) => {
                    let end = base + TAU;
                    if !value.is_finite() || !base.is_finite() || end <= base {
                        return None;
                    }
                    if (base..end).contains(&value) {
                        return Some(value);
                    }
                    let offset = value - base;
                    if !offset.is_finite() {
                        return None;
                    }
                    let wrapped = base + offset.rem_euclid(TAU);
                    // Both rem_euclid and the addition can round up to the
                    // exclusive endpoint for a sample just before the seam.
                    if wrapped >= end { base } else { wrapped }
                }
                None => value,
            };
            v.is_finite().then_some(v)
        };
        match self {
            Self::Free => wrap(start + travel),
            Self::Step(step) => wrap(start + quantise(travel, step)?),
            Self::Targets { values, tolerance } => {
                if !tolerance.is_finite() || tolerance < 0.0 {
                    return None;
                }
                let raw = wrap(start + travel)?;
                let mut best = if travel == 0.0 { start } else { raw };
                let mut distance = f64::INFINITY;
                for &target in values {
                    let gap = (raw - wrap(target)?).abs();
                    let gap = if wrap_from.is_some() {
                        gap.min((TAU - gap).abs())
                    } else {
                        gap
                    };
                    if gap <= tolerance && gap < distance {
                        best = target;
                        distance = gap;
                    }
                }
                Some(best)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::FRAC_PI_2;

    #[test]
    fn endpoint_mapping_keeps_free_motion_local_and_rejects_overflow() {
        let map = SpanMap::new(0.5, 20.).unwrap();
        assert_eq!(map.display(12.), Some(6.));
        assert_eq!(map.endpoint(12.), Some(26.));
        assert_eq!(map.field(29.), Some(18.));
        assert_eq!(map.moved(12., 3.), Some(18.));
        assert_eq!(SpanMap::new(1., 1e25).unwrap().moved(2., 0.25), Some(2.25));
        assert!(SpanMap::new(f64::INFINITY, 0.).is_none());
        assert!(SpanMap::new(1., f64::NAN).is_none());
        assert!(map.field(f64::MAX).is_none());
        assert!(map.moved(0., f64::MAX).is_none());
        assert_eq!(quantise_bounded(3., 1., None, Some(2.8)), Some(2.));
        assert_eq!(quantise_bounded(-3., 1., Some(-2.8), None), Some(-2.));
        assert!(quantise_bounded(1., 1., Some(0.25), Some(0.75)).is_none());
    }

    #[test]
    fn a_quarter_turn_about_a_reversed_axis_has_negative_travel() {
        let start = Sample::Point([4.0, 3.0, 9.0]);
        let turn = Turn::new([2.0, 3.0, 1.0], [0.0, 0.0, -2.0], start).unwrap();
        let (_, radians) = turn.advance(Sample::Point([2.0, 5.0, 1.0])).unwrap();
        assert!((radians + FRAC_PI_2).abs() < 1e-14);
    }

    #[test]
    fn periodic_targets_span_the_seam_and_steps_refuse_imprecise_counts() {
        let snap = Snap::Targets {
            values: &[0.1, 0.0],
            tolerance: 0.02,
        };
        assert_eq!(snap.apply(0.0, -0.01, Some(0.0)), Some(0.0));
        assert_eq!(Snap::Free.apply(0.0, -1e-16, Some(0.0)), Some(0.0));
        assert_eq!(Snap::Step(1.0).apply(0.25, -1.75, None), Some(-1.75));
        assert_eq!(quantise(1e20, 1.0), None);
        assert_eq!(quantise(1.0, 0.0), None);
    }

    #[test]
    fn winding_preserves_a_small_negative_sine_and_exact_half_turn_ties() {
        let turn = Turn::new([0.; 3], [0., 0., 1.], Sample::Point([1., 0., 0.])).unwrap();
        let (near, a) = turn.advance(Sample::Point([-1., -5e-13, 0.])).unwrap();
        assert!(a < 0. && (a + 2. * FRAC_PI_2).abs() < 1e-12);
        let (_, b) = near.advance(Sample::Point([0., 1., 0.])).unwrap();
        assert!((b + 3. * FRAC_PI_2).abs() < 1e-12);
        let (_, tie) = turn.advance(Sample::Point([-1., -0., 0.])).unwrap();
        assert_eq!(tie, 2. * FRAC_PI_2);
    }

    #[test]
    fn turn_radius_ignores_large_axial_offsets() {
        let axis = [1., 1., 6.];
        assert!(Turn::new([0.; 3], axis, Sample::Point(axis)).is_none());
        let oblique = Turn::new([0.; 3], axis, Sample::Point([1., -1., 0.])).unwrap();
        assert!(oblique.advance(Sample::Point(axis)).is_none());
        let turn = Turn::new([0.; 3], [0., 0., 1.], Sample::Point([0., 1., 1e15])).unwrap();
        for z in [0., 1e15, -1e15] {
            let (_, angle) = turn.advance(Sample::Point([1., 0., z])).unwrap();
            assert!((angle + FRAC_PI_2).abs() < 1e-14);
            assert!(turn.advance(Sample::Point([0., 0., z])).is_none());
        }
    }

    #[test]
    fn bounded_ticks_move_one_step_inward_only_if_required() {
        for tick in [4_503_599_627_369_497., -4_503_599_627_369_497.] {
            let single = tick * 0.1;
            assert_eq!(
                quantise_bounded(0., 0.1, Some(single), Some(single)),
                Some(single)
            );
        }
        let bound = 3. * 0.1;
        assert_eq!(
            quantise_bounded(0.2, 0.1, Some(bound), Some(0.35)),
            Some(bound)
        );
        assert_eq!(
            quantise_bounded(-0.2, 0.1, Some(-0.35), Some(-bound)),
            Some(-bound)
        );
        assert_eq!(quantise_bounded(0.6, 0.3, Some(0.9), Some(1.5)), Some(1.2));
        assert_eq!(
            quantise_bounded(-0.6, 0.3, Some(-1.5), Some(-0.9)),
            Some(-1.2)
        );
        assert_eq!(quantise_bounded(0.6, 0.3, Some(0.9), Some(1.1)), None);
        assert_eq!(
            quantise_bounded(0.6, 0.3, Some(3. * 0.3), Some(1.5)),
            Some(3. * 0.3)
        );
    }
}
