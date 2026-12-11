//! 3D Blend Curve (#7831): one curve that joins an end of a 3D sketch curve to an end of another
//! and is tangent (G1) to both where it meets them.
//!
//! The blend is the cubic Bézier `A`, `A + a·L/3`, `B + b·L/3`, `B`: `A` and `B` are the two
//! ends, `a` and `b` the unit directions in which each curve would run on past its end, and `L`
//! the distance from `A` to `B`. A Bézier leaves its first control point towards the second and
//! arrives at its last from the one before, so the blend leaves `A` along `a` and arrives at `B`
//! against `b`: it continues the first curve and runs into the second. This is the construction
//! the Blend Curve on the sketch plane makes at G1. It is kept as a 3D control point spline of
//! degree 3, which over four control points is that Bézier.
//!
//! Each direction is read from the curve's exact form at its end: a line's two points, an arc's
//! circle, a control point spline's first or last leg, a fit point spline's own cubic, and the
//! record curve of an edge included from the model. Only a curve that is known as nothing but
//! its points (one projected onto a face, say) gives the direction of its last segment.

use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::curves::{self, CurveAt, CurveOrder};

use crate::model::{Result, Sketch, SketchError};
use crate::wire::{Wire, WireCurve, WireSpace};

/// Degree of the curve a 3D blend is kept as.
const BLEND_DEGREE: u8 = 3;

/// An end of a 3D sketch curve: where it starts or where it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireEnd {
    Start,
    End,
}

/// The unit direction from the first of two points to the second, when they differ.
fn towards(from: Option<&Vec3>, to: Option<&Vec3>) -> Option<Vec3> {
    (*to? - *from?).normalized().filter(|d| d.is_finite())
}

/// The unit direction in which the exact piece `piece` runs on past the place `at`, one of its
/// two ends: its tangent there, turned to point away from its other end. `natural` says which
/// end of the interval `at` is when both are at the same place (a closed curve).
fn exact_leaving(piece: &WireCurve, at: Vec3, natural: WireEnd) -> Option<Vec3> {
    let eval = |t, order| curves::curve_at(&piece.curve, t, order).ok().flatten();
    let [t0, t1] = piece.interval;
    let (d0, d1) = (eval(t0, CurveOrder::Point)?.point().dist(at), eval(t1, CurveOrder::Point)?.point().dist(at));
    let at_first = match natural {
        WireEnd::Start => d0 <= d1 + 1e-9,
        WireEnd::End => d0 + 1e-9 < d1,
    };
    let (here, other) = if at_first { (t0, t1) } else { (t1, t0) };
    let Some(CurveAt::Jet { tangent, .. }) = eval(here, CurveOrder::Jet) else {
        return None;
    };
    Some(if here >= other { tangent } else { tangent * -1.0 })
}

impl Wire {
    /// Where the curve ends at `end`, and the unit direction in which it would run on past that
    /// end (see the module notes for where the direction comes from). `None` for a 3D point,
    /// and for a curve with no direction there.
    pub fn end_leaving(&self, end: WireEnd) -> Option<(Vec3, Vec3)> {
        if self.pts.len() < 2 {
            return None;
        }
        let start = end == WireEnd::Start;
        let at = *(if start { self.pts.first() } else { self.pts.last() })?;
        // The last segment of a polyline, read outwards.
        let segment = |pts: &[Vec3]| {
            if start { towards(pts.get(1), pts.first()) } else { towards(pts.get(pts.len().checked_sub(2)?), pts.last()) }
        };
        let exact_end = if start { self.exact.first() } else { self.exact.last() };
        let leaving = if let Some(arc) = &self.arc {
            // The arc runs counter-clockwise about its normal: its tangent is normal × radius.
            let along = arc.normal.cross((if start { arc.start } else { arc.end }) - arc.center);
            (along * if start { -1.0 } else { 1.0 }).normalized()
        } else if self.link.is_none() && self.control.is_some() {
            // A clamped B-spline leaves its first control point towards the second.
            segment(&self.fit)
        } else if self.link.is_none() && self.fit.len() >= 3 {
            let pieces = solidcraft_geom::catmull_rom::beziers(&self.fit)?;
            let piece = if start { pieces.first() } else { pieces.last() }?;
            let outwards: Vec<Vec3> = if start { piece.to_vec() } else { piece.iter().rev().copied().collect() };
            // A Bézier leaves its end along its first leg, or the next where that has no length.
            let end_point = outwards.first();
            outwards.iter().skip(1).find_map(|q| towards(Some(q), end_point))
        } else if let Some(piece) = exact_end {
            exact_leaving(piece, at, end).or_else(|| segment(&self.pts))
        } else {
            segment(&self.pts)
        }?;
        leaving.is_finite().then_some((at, leaving))
    }
}

impl Sketch {
    /// Join end `a` of one 3D curve to end `b` of another (each the curve's id and which end)
    /// with a curve tangent to both: a 3D control point spline of degree 3 over
    /// [`Sketch::blend_control_points`], in the curves' own coordinates. Returns the new curve's
    /// id. Refused, with the sketch as it was, where there are no such control points.
    pub fn blend_wire_ends(&mut self, a: (&str, WireEnd), b: (&str, WireEnd)) -> Result<String> {
        let (control, space) = self.blend_control_points(a, b)?;
        self.add_drawn_control_in(&control, BLEND_DEGREE, space)
    }

    /// The four control points of the blend from end `a` of one 3D curve to end `b` of another
    /// (the module notes have the construction), and the coordinates the two curves are kept in.
    /// The two ends may be of one curve. Refused for a curve that is not there, a 3D point, an
    /// end with no direction, two ends at one place, and two curves kept in different
    /// coordinates.
    pub fn blend_control_points(&self, a: (&str, WireEnd), b: (&str, WireEnd)) -> Result<([Vec3; 4], WireSpace)> {
        let read = |(id, end): (&str, WireEnd)| -> Result<(Vec3, Vec3, WireSpace)> {
            let w = self.wires.iter().find(|w| w.id == id).ok_or_else(|| SketchError::Unknown(id.to_string()))?;
            if w.pts.len() < 2 {
                return Err(SketchError::Invalid(format!("`{id}` is a 3D point: a blend joins the ends of curves")));
            }
            let (at, leaving) = w.end_leaving(end).ok_or_else(|| SketchError::Invalid(format!("`{id}` has no direction at that end")))?;
            Ok((at, leaving, w.space))
        };
        let ((pa, ta, space), (pb, tb, space_b)) = (read(a)?, read(b)?);
        if space != space_b {
            return Err(SketchError::Invalid(format!(
                "`{}` and `{}` are kept in different coordinates (one stays in the world, one follows its component): draw one of them again",
                a.0, b.0
            )));
        }
        let span = pa.dist(pb);
        if span.is_nan() || span < 1e-9 {
            return Err(SketchError::Invalid("the two ends are at the same place: there is nothing to join".into()));
        }
        // Neighbouring control points always differ: each inner one is a third of the span from
        // its own end, so the two are at least a third of the span apart.
        let reach = span / 3.0;
        Ok(([pa, pa + ta * reach, pb + tb * reach, pb], space))
    }
}

#[cfg(test)]
#[path = "wire_blend_tests.rs"]
mod tests;
