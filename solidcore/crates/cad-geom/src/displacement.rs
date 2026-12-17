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

    fn radial(self, pivot: Triple, axis: Triple) -> Option<Triple> {
        let p = self.on_plane(pivot, axis)?;
        let direction = vector::direction_between(pivot, p)?;
        let [_, radial] = affine::frame_axes(axis, direction)?;
        Some(radial)
    }
}

/// A directed axis and initial coordinate.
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
pub struct Turn {
    pivot: Triple,
    axis: Triple,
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
            previous,
            radians: 0.0,
        })
    }

    /// The next state and total travel in radians, before any rounding.
    /// Each step must be below half a revolution for unambiguous winding.
    /// An exact half-turn is positive, as in [`vector::signed_unit_angle`].
    pub fn advance(&self, sample: Sample) -> Option<(Self, f64)> {
        let previous = sample.radial(self.pivot, self.axis)?;
        let radians = self.radians + vector::signed_unit_angle(self.axis, self.previous, previous)?;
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
                let mut best = raw;
                let mut distance = f64::INFINITY;
                for &target in values {
                    let target = wrap(target)?;
                    let gap = (raw - target).abs();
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
}
