//! Not upstream (solidcraft#40416): the line between two points of a fillet surface, drawn so
//! that it does not turn where the surface changes its scale.
//!
//! A line straight in a surface's parameters is smooth on the surface only while the surface's
//! derivatives are continuous along it. A fillet surface has stations, u knots of full
//! multiplicity, where it may stay smooth and yet run on faster or slower. A straight line that
//! slants across such a station turns there: by 1.4 degrees where the speed along u changes by
//! 4.8 percent and the line crosses at a middling slant, more than the body check allows an
//! edge's curve. The line drawn here has a vertex at the station instead, and keeps its heading
//! on the surface across it.

use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::math::{Vec3, EFF_ZERO, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::surface::surface::Surface;

/// The cosine of the turn the body check allows an edge's curve, 1 degree: a line that turns
/// less at every station is left as it is.
const ALLOWED_TURN: f64 = 0.999_847_695_156_391_3;

/// The cosine of the greatest turn the line drawn here may keep at a station, half a degree. A
/// station where the surface itself has a crease leaves more, and no line is drawn.
const KEPT_TURN: f64 = 0.999_961_923_064_171_3;

/// The most steps to the heading that reaches the end point. The end moves nearly in
/// proportion to the heading, and four to eight steps are usual.
const MOST_STEPS: usize = 30;

/// How near the end point the line has to come, in v: the last piece is drawn to the end point
/// itself, so this only turns it by as much.
const NEAR_END: f64 = 1e-10;

/// One line shot from the start point: its vertices at the stations, the v it reaches at the
/// end point's u, and the cosine of its greatest turn at a station.
struct Shot {
    vertices: Vec<Point2>,
    reached: f64,
    turn: f64,
}

/// The stations between two ends, in the order the line crosses them.
struct Crossing<'a> {
    surface: &'a Surface,
    ends: [Point2; 2],
    stations: Vec<f64>,
}

/// The line on `surface` from `start` to `end`, of pieces straight in the parameters that meet
/// on the surface's u stations, each piece leaving its station with the heading on the surface
/// the one before arrived with. `None` where the straight line turns by no more than an edge's
/// curve may, and where no such line is found: the straight line is to be kept then.
///
/// # Errors
///
/// Those of reading the surface's knots and domain, of its evaluations and of making the curve.
pub(super) fn steady_line(
    k: &Kernel,
    surface: &Surface,
    [start, end]: [Point2; 2],
) -> Result<Option<Curve>> {
    let run = end.x - start.x;
    if run.is_nan() || run.abs() <= EFF_ZERO_SQRT {
        return Ok(None);
    }
    let (knots, _) = surface.knots_with_nurb(k, SurfParamType::U, None)?;
    // a station at an end of the line turns nothing
    let mut stations: Vec<f64> = knots
        .into_iter()
        .filter(|u| {
            let along = (u - start.x) / run;
            along > EFF_ZERO_SQRT && along < 1.0 - EFF_ZERO_SQRT
        })
        .collect();
    if stations.is_empty() {
        return Ok(None);
    }
    if run < 0.0 {
        stations.reverse();
    }
    let crossing = Crossing {
        surface,
        ends: [start, end],
        stations,
    };
    let slope = (end.y - start.y) / run;
    if crossing
        .greatest_turn_of_the_straight_line(k, slope)?
        .is_none_or(|turn| turn >= ALLOWED_TURN)
    {
        return Ok(None);
    }
    let Some(shot) = crossing.aimed(k, slope)? else {
        return Ok(None);
    };
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    if shot.turn < KEPT_TURN || !shot.vertices.iter().all(|&p| domain.contains_point(p, 0.0)) {
        return Ok(None);
    }

    let mut points = vec![start];
    points.extend(shot.vertices);
    points.push(end);
    let mut line_knots = vec![0.0];
    line_knots.extend(points.iter().map(|p| (p.x - start.x) / run));
    line_knots.push(1.0);
    let controls = points
        .iter()
        .map(|p| CPoint::new(p.x, p.y, NOZ, NOW))
        .collect();
    let nurb = crate::nurbs::crv_basic::Curve::new(controls, 1, line_knots)?;
    Ok(Some(Curve::from(BSplineCurve::from_nurb(nurb, 2, false))))
}

impl Crossing<'_> {
    /// The surface's `(S_u, S_v)` at `at` on the side a line of the slope `slope` arrives from,
    /// or leaves to.
    fn derivatives(
        &self,
        k: &Kernel,
        at: Point2,
        slope: f64,
        leaving: bool,
    ) -> Result<(Vec3, Vec3)> {
        let [start, end] = self.ends;
        let du = if end.x > start.x { 1.0 } else { -1.0 };
        // the span starting at the knot is ahead of a rising parameter
        let rising = |rate: f64| if leaving { rate >= 0.0 } else { rate < 0.0 };
        let (_, along, across) =
            self.surface
                .evaluate_1st_derivatives(k, at, rising(du), rising(du * slope))?;
        Ok((along, across))
    }

    /// The cosine of the greatest turn on the surface, at a station, of the line straight in the
    /// parameters. `None` where a heading vanishes.
    fn greatest_turn_of_the_straight_line(&self, k: &Kernel, slope: f64) -> Result<Option<f64>> {
        let [start, _] = self.ends;
        let mut greatest = 1.0_f64;
        for &u in &self.stations {
            let at = Point2::new(u, start.y + slope * (u - start.x));
            let (along, across) = self.derivatives(k, at, slope, false)?;
            let (along_on, across_on) = self.derivatives(k, at, slope, true)?;
            let Some(turn) = turn(along + across * slope, along_on + across_on * slope) else {
                return Ok(None);
            };
            greatest = greatest.min(turn);
        }
        Ok(Some(greatest))
    }

    /// The line that leaves the start point with the slope `slope` (v over u). At a station the
    /// surface runs on with `S_u' = a S_u + b S_v`, so the heading `S_u + m S_v` is
    /// `(S_u' + (a m - b) S_v) / a` there: the slope becomes `a m - b`. `None` where the surface
    /// has no such `a > 0`, or a heading vanishes.
    fn shot(&self, k: &Kernel, mut slope: f64) -> Result<Option<Shot>> {
        let [mut at, end] = self.ends;
        let mut vertices = Vec::with_capacity(self.stations.len());
        let mut greatest = 1.0_f64;
        for &u in &self.stations {
            at = Point2::new(u, at.y + slope * (u - at.x));
            let (along, across) = self.derivatives(k, at, slope, false)?;
            let (along_on, across_on) = self.derivatives(k, at, slope, true)?;
            let (uu, uv, vv) = (along.dot(along), along.dot(across), across.dot(across));
            let area = uu * vv - uv * uv;
            if area.is_nan() || area <= EFF_ZERO * uu * vv {
                return Ok(None);
            }
            let (on_u, on_v) = (along_on.dot(along), along_on.dot(across));
            let a = (on_u * vv - on_v * uv) / area;
            let b = (on_v * uu - on_u * uv) / area;
            let on = a * slope - b;
            if a.is_nan() || a <= EFF_ZERO || !on.is_finite() {
                return Ok(None);
            }
            let Some(turn) = turn(along + across * slope, along_on + across_on * on) else {
                return Ok(None);
            };
            greatest = greatest.min(turn);
            vertices.push(at);
            slope = on;
        }
        Ok(Some(Shot {
            vertices,
            reached: at.y + slope * (end.x - at.x),
            turn: greatest,
        }))
    }

    /// The line of [`Self::shot`] that reaches the end point, found by secants from the slope
    /// `slope` of the straight line.
    fn aimed(&self, k: &Kernel, slope: f64) -> Result<Option<Shot>> {
        let [start, end] = self.ends;
        let near = NEAR_END * (1.0 + end.y.abs());
        let Some(first) = self.shot(k, slope)? else {
            return Ok(None);
        };
        let (mut last, mut last_miss) = (slope, first.reached - end.y);
        if last_miss.abs() <= near {
            return Ok(Some(first));
        }
        let mut next = slope - last_miss / (end.x - start.x);
        for _ in 0..MOST_STEPS {
            let Some(shot) = self.shot(k, next)? else {
                return Ok(None);
            };
            let miss = shot.reached - end.y;
            if miss.abs() <= near {
                return Ok(Some(shot));
            }
            let step = miss * (next - last) / (miss - last_miss);
            if !step.is_finite() {
                return Ok(None);
            }
            (last, last_miss) = (next, miss);
            next -= step;
        }
        Ok(None)
    }
}

/// The cosine of the angle between two headings, `None` where one vanishes.
fn turn(arriving: Vec3, leaving: Vec3) -> Option<f64> {
    let turn = arriving.unitize().ok()?.dot(leaving.unitize().ok()?);
    turn.is_finite().then_some(turn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::b_spline_surface::BSplineSurface;

    /// Two flat strips of unit width that meet along `x = 1`, the station `u = 1`: `x = u` up to
    /// it and from there on `scale` times as fast, rising by `rise` over the strip.
    fn two_strips(scale: f64, rise: f64) -> Surface {
        let row = |x: f64, z: f64| [0.0, 1.0].map(|y| CPoint::new(x, y, z, NOW)).to_vec();
        let net = vec![row(0.0, 0.0), row(1.0, 0.0), row(1.0 + scale, rise)];
        let nurb = crate::nurbs::srf_basic::Surface::new(
            net,
            1,
            1,
            vec![0.0, 0.0, 1.0, 2.0, 2.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        Surface::from(BSplineSurface::from_nurb(nurb, false))
    }

    /// #40416: across a flat surface that runs on 5 percent faster from a station, the line
    /// straight in the parameters turns by 1.1 degrees. The one drawn here is the straight line
    /// in space, which meets the station at 1 / 2.05 of its height, drawn either way.
    #[test]
    fn a_line_across_a_change_of_scale_keeps_its_heading() {
        let k = &Kernel::default();
        let surface = two_strips(1.05, 0.0);
        let ends = [Point2::new(0.0, 0.0), Point2::new(2.0, 1.0)];
        for ends in [ends, [ends[1], ends[0]]] {
            let line = steady_line(k, &surface, ends).unwrap().unwrap();
            let span = line.natural_interval();
            for (t, want) in [
                (span.min(), ends[0]),
                (0.5, Point2::new(1.0, 1.0 / 2.05)),
                (span.max(), ends[1]),
            ] {
                let at = line.evaluate_point(k, t).unwrap();
                let off = Point2::new(at.x, at.y).distance(want);
                assert!(off < 1e-9, "{at:?} for {want:?}");
            }
            for step in 0..=10 {
                let at = line.evaluate_point(k, f64::from(step) / 10.0).unwrap();
                let p = surface.evaluate_point(k, Point2::new(at.x, at.y)).unwrap();
                assert!((p.y - p.x / 2.05).abs() < 1e-9, "{p:?} is off the line");
            }
        }
    }

    /// The straight line is kept where it turns by no more than an edge's curve may, where it
    /// crosses no station, where it runs along one, and where the surface itself has a crease.
    #[test]
    fn a_line_that_needs_no_bend_or_cannot_be_mended_by_one_is_left_straight() {
        let k = &Kernel::default();
        let slanted = [Point2::new(0.0, 0.0), Point2::new(2.0, 1.0)];
        for (what, scale, rise, ends) in [
            ("one speed", 1.0, 0.0, slanted),
            ("a small change of speed", 1.02, 0.0, slanted),
            (
                "short of the station",
                1.05,
                0.0,
                [Point2::new(0.0, 0.0), Point2::new(0.9, 1.0)],
            ),
            (
                "from the station",
                1.05,
                0.0,
                [Point2::new(1.0, 0.0), Point2::new(2.0, 1.0)],
            ),
            (
                "along the station",
                1.05,
                0.0,
                [Point2::new(1.0, 0.0), Point2::new(1.0, 1.0)],
            ),
            ("a crease", 1.05, 0.1, slanted),
        ] {
            let line = steady_line(k, &two_strips(scale, rise), ends).unwrap();
            assert!(line.is_none(), "{what}");
        }
    }
}
