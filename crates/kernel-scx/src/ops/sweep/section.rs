//! SolidCraft profiles (`Region2`, `Loop2`, `Seg2` on a `Plane`) as scx's planar regions in an scx
//! frame (`scx_planar::Region` / `Segment` in a `Frame`'s `x, y` plane).
//!
//! The frame is any frame whose plane is the profile's: its origin and its z (the profile's normal
//! or its opposite) are the caller's, and its x is turned so that a whole circle's seam, which scx
//! puts at the frame's `+x` from the centre, lies where SolidCraft's circle starts (the first whole
//! circle of the profile's). Each sketch point is carried to the world and back into the frame,
//! and an arc's sense turns over where the frame's z is the profile's normal reversed.

use crate::scx::gaps::{Gap, unported};
use crate::scx::ops::profile::PlannedDrawn;
use solidcraft_math::det::DetMath as _;
use std::f64::consts::TAU;

use scx_num::frame::{Frame, Sense};
use scx_num::vector2d::Point2;
use scx_num::vector3d::{Point3, Vec3 as XVec3};
use scx_planar::{PlanarError, Region, Segment};
use solidcraft_kernel_api::{BackendError, Loop2, Plane, Region2, Seg2, Vec2};

fn w(v: solidcraft_kernel_api::Vec3) -> XVec3 {
    XVec3::new(v.x, v.y, v.z)
}

/// The world point of the sketch point `p` on `plane`.
pub(crate) fn world(plane: &Plane, p: Vec2) -> Point3 {
    let o = plane.origin;
    Point3::new(o.x + plane.x.x * p.x + plane.y.x * p.y, o.y + plane.x.y * p.x + plane.y.y * p.y, o.z + plane.x.z * p.x + plane.y.z * p.y)
}

/// The unit normal of `plane` (`x × y`).
pub(crate) fn normal(plane: &Plane) -> Option<XVec3> {
    w(plane.x).cross(w(plane.y)).normalized().map(|n| *n)
}

/// Whether `seg` is a whole circle (one arc of a full turn).
fn whole_circle(seg: &Seg2) -> Option<(Vec2, f64, f64)> {
    match *seg {
        Seg2::Arc { center, radius, start, sweep } if (sweep.abs() - TAU).abs() <= 1e-9 => Some((center, radius, start)),
        _ => None,
    }
}

/// The frame at `origin` with axis `z` in `plane`'s plane (z along its normal either way): x is the
/// direction from the centre of the profile's first whole circle to where it starts, or the
/// plane's x.
pub(crate) fn frame_on<'a>(plane: &Plane, origin: Point3, z: XVec3, loops: impl IntoIterator<Item = &'a Loop2>) -> Result<Frame, BackendError> {
    let start = loops.into_iter().find_map(|l| match l.segs.as_slice() {
        [s] => whole_circle(s).map(|(_, _, a)| a),
        _ => None,
    });
    let x = match start {
        Some(a) => w(plane.x) * a.det_cos() + w(plane.y) * a.det_sin(),
        None => w(plane.x),
    };
    Frame::new(origin, z, x).ok_or_else(|| BackendError::Invalid("scx: the profile's frame is degenerate".into()))
}

/// Sketch points of `plane` in `frame`'s `x, y` coordinates.
pub(crate) struct Into2 {
    plane: Plane,
    origin: Point3,
    x: XVec3,
    y: XVec3,
    /// The frame's z is the profile's normal reversed: arcs turn the other way.
    flip: bool,
}

impl Into2 {
    /// The map from `plane`'s sketch coordinates into `frame`'s (whose plane must be `plane`'s).
    pub(crate) fn new(plane: &Plane, frame: &Frame) -> Result<Self, BackendError> {
        let n = normal(plane).ok_or_else(|| BackendError::Invalid("scx: the profile's plane is degenerate".into()))?;
        Ok(Self { plane: *plane, origin: frame.origin(), x: *frame.x(), y: *frame.y(), flip: n.dot(*frame.z()) < 0.0 })
    }

    fn p(&self, p: Vec2) -> Point2 {
        let d = world(&self.plane, p) - self.origin;
        Point2::new(d.dot(self.x), d.dot(self.y))
    }

    fn sense(&self, ccw: bool) -> Sense {
        if ccw != self.flip { Sense::Forward } else { Sense::Reversed }
    }

    /// The segment `seg` as scx's.
    pub(crate) fn segment(&self, seg: &Seg2) -> Result<Segment, BackendError> {
        Ok(match *seg {
            Seg2::Line { a, b } => Segment::line(self.p(a), self.p(b)),
            Seg2::Arc { center, radius, start, sweep } => {
                if !(radius.is_finite() && radius > 0.0 && sweep.is_finite() && sweep != 0.0 && sweep.abs() <= TAU + 1e-9) {
                    return Err(BackendError::Invalid("scx: a profile arc of no radius or sweep".into()));
                }
                if whole_circle(seg).is_some() {
                    // The sketch's seam (`Segment::circle_from`).
                    let at = Vec2::new(center.x + radius * start.det_cos(), center.y + radius * start.det_sin());
                    let seam = (self.p(at) - self.p(center))
                        .normalized()
                        .ok_or_else(|| BackendError::Invalid("scx: a profile circle with no seam direction".into()))?;
                    Segment::circle_from(self.p(center), radius, seam, self.sense(sweep > 0.0))
                } else {
                    let at = |a: f64| Vec2::new(center.x + radius * a.det_cos(), center.y + radius * a.det_sin());
                    Segment::arc(self.p(center), self.p(at(start)), self.p(at(start + sweep)), self.sense(sweep > 0.0))
                }
            }
            Seg2::Cubic { p0, p1, p2, p3 } => Segment::cubic(self.p(p0), self.p(p1), self.p(p2), self.p(p3)),
            // Any weight (an ellipse, parabola or hyperbola arc) and any Bézier degree.
            Seg2::Conic { a, apex, b, w } => Segment::conic(self.p(a), self.p(apex), self.p(b), w)
                .ok_or_else(|| BackendError::Invalid(format!("scx: a profile conic of weight {w} scx does not read")))?,
            Seg2::Bezier { n, p } => crate::scx::ops::bezier(n, &p, |q| self.p(q))?,
        })
    }

    /// The loop `lp` as scx's segments, in its order.
    pub(crate) fn segments(&self, lp: &Loop2) -> Result<Vec<Segment>, BackendError> {
        lp.segs.iter().map(|s| self.segment(s)).collect()
    }

    /// `region` (its outer loop alone unless `holes`) as an scx region as drawn at `res`
    /// ([`scx_planar::Region::drawn`]: a cubic that turns past a half turn is halved), with the
    /// number of each segment given ([`loop_bases`]).
    pub(crate) fn region(&self, region: &Region2, holes: bool, res: scx_num::units::Resolution) -> Result<PlannedDrawn, BackendError> {
        let taken: Vec<&Loop2> = if holes { region.loops().collect() } else { vec![&region.outer] };
        let mut segs = taken.iter().map(|l| self.segments(l)).collect::<Result<Vec<_>, _>>()?.into_iter();
        let outer = segs.next().ok_or_else(|| BackendError::Invalid("scx: a profile with no loop".into()))?;
        let numbers = loop_bases(taken.iter().copied()).iter().zip(&taken).map(|(b, l)| (0..l.segs.len()).map(|s| vec![b + s]).collect()).collect();
        let drawn = Region::drawn(outer, segs.collect(), res).map_err(|e| match e {
            // One curve that meets itself bounds no one area.
            PlanarError::Crossing { a, b } | PlanarError::Touching { a, b } if a == b => {
                BackendError::Invalid("the profile curve crosses itself".into())
            }
            e => unported(Gap::ScxRefuses, format!("scx_planar::Region::drawn refuses the profile: {e}")),
        })?;
        match drawn.lobes() {
            [] => Ok(PlannedDrawn { drawn, numbers }),
            _ => Err(unported(Gap::ScxRefuses, "a profile with a circle outside its outline: scx builds the lobe only in a straight extrusion")),
        }
    }
}

/// The profile segment numbers of a region's loops (outer loop, then holes, as SolidCraft numbers
/// them): the first number of each loop.
pub(crate) fn loop_bases<'a>(loops: impl IntoIterator<Item = &'a Loop2>) -> Vec<usize> {
    let mut base = 0;
    loops
        .into_iter()
        .map(|l| {
            let b = base;
            base += l.segs.len();
            b
        })
        .collect()
}
