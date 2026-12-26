//! SolidCraft profile segments (`Seg2`) as scx planar segments (`scx_planar::Segment`), through a
//! rigid map of the sketch plane onto the scx frame's `x, y` plane.

use solidcraft_math::det::DetMath as _;
use std::f64::consts::TAU;

use scx_num::frame::Sense;
use scx_num::vector2d::Point2;
use scx_planar::Segment;
use solidcraft_kernel_api::{BackendError, Seg2, Vec2};

/// A rigid map of sketch coordinates onto a frame's: `p' = m p + o`, `flip` when it mirrors.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Map2 {
    pub m: [[f64; 2]; 2],
    pub o: [f64; 2],
    /// The y axis is the axis of a revolve: a point beside it by no more than the rounding of
    /// this map stands on it.
    pub on_axis: bool,
}

impl Map2 {
    /// The sketch coordinates turned by `-theta` (the frame's x axis at angle `theta`).
    pub(crate) fn turned(theta: f64) -> Map2 {
        let (s, c) = theta.det_sin_cos();
        Map2 { m: [[c, s], [-s, c]], o: [0.0, 0.0], on_axis: false }
    }

    pub(crate) fn flips(&self) -> bool {
        self.m[0][0] * self.m[1][1] - self.m[0][1] * self.m[1][0] < 0.0
    }

    pub(crate) fn at(&self, p: Vec2) -> [f64; 2] {
        [self.m[0][0] * p.x + self.m[0][1] * p.y + self.o[0], self.m[1][0] * p.x + self.m[1][1] * p.y + self.o[1]]
    }

    fn point(&self, p: Vec2) -> Point2 {
        let [x, y] = self.at(p);
        let [[a, b], _] = self.m;
        let rounding = 8.0 * f64::EPSILON * ((a * p.x).abs() + (b * p.y).abs() + self.o[0].abs());
        Point2::new(if self.on_axis && x.abs() <= rounding { 0.0 } else { x }, y)
    }
}

/// How near a full turn an arc's sweep is taken as a whole circle.
const WHOLE: f64 = 1e-9;

/// `s` mapped by `map` as scx's segment. A whole circle keeps the sketch's seam
/// (`Segment::circle_from`).
pub(crate) fn segment(s: &Seg2, map: &Map2) -> Result<Segment, BackendError> {
    let flip = map.flips();
    let sense = |ccw: bool| if ccw != flip { Sense::Forward } else { Sense::Reversed };
    Ok(match *s {
        Seg2::Line { a, b } => Segment::line(map.point(a), map.point(b)),
        Seg2::Arc { center, radius, start, sweep } => {
            if !(radius.is_finite() && radius > 0.0 && sweep.is_finite() && start.is_finite()) || sweep.abs() > TAU + WHOLE {
                return Err(BackendError::Invalid(format!("an arc of radius {radius} sweeping {sweep}")));
            }
            if (sweep.abs() - TAU).abs() <= WHOLE {
                let at = |a: f64| Vec2::new(center.x + radius * a.det_cos(), center.y + radius * a.det_sin());
                let seam = map.point(at(start)) - map.point(center);
                let seam = seam.normalized().ok_or_else(|| BackendError::Invalid(format!("a circle of radius {radius} with no seam direction")))?;
                Segment::circle_from(map.point(center), radius, seam, sense(sweep > 0.0))
            } else {
                let at = |a: f64| Vec2::new(center.x + radius * a.det_cos(), center.y + radius * a.det_sin());
                Segment::arc(map.point(center), map.point(at(start)), map.point(at(start + sweep)), sense(sweep > 0.0))
            }
        }
        Seg2::Cubic { p0, p1, p2, p3 } => Segment::cubic(map.point(p0), map.point(p1), map.point(p2), map.point(p3)),
        // Any weight (an ellipse, parabola or hyperbola arc) and any Bézier degree.
        Seg2::Conic { a, apex, b, w } => Segment::conic(map.point(a), map.point(apex), map.point(b), w)
            .ok_or_else(|| BackendError::Invalid(format!("a conic of weight {w} scx does not read")))?,
        Seg2::Bezier { n, p } => crate::scx::ops::bezier(n, &p, |q| map.point(q))?,
    })
}

/// Whether `s` and `t` are free-form pieces (conics or Béziers) of one degree.
pub(crate) fn free_form_degree(s: &Seg2) -> Option<u8> {
    match *s {
        Seg2::Conic { .. } => Some(2),
        Seg2::Cubic { .. } => Some(3),
        Seg2::Bezier { n, .. } => Some(n),
        Seg2::Line { .. } | Seg2::Arc { .. } => None,
    }
}
