//! The corner an intersection curve turns on a `C0` knot line of a surface (not upstream;
//! tangency-labs/solidcraft#18488).
//!
//! Upstream: none. `SmSurfaceIntersector::TraceCurve`
//! (`source/SMLib/src/SmSurfaceIntersector.cpp`) ends the curve there.
//!
//! | Rust                                  | Upstream |
//! |---------------------------------------|----------|
//! | [`SurfaceIntersector::corner_ahead`]  | none     |
//! | [`SurfaceIntersector::turn_corner`]   | none     |
//!
//! **Why.** Across a knot of multiplicity at least the degree a B-spline surface is only
//! `C0`. Where its normal jumps there (a crease: the knot of a degree-1 profile swept
//! into an extrusion, a fold of a degree-1 surface), the intersection curve's tangent
//! `n1 x n2` jumps with it: the curve turns a corner on the line. The trace's span test
//! (`test_span_accuracy`) refuses a span whose end tangents differ by more than the angle
//! tolerance, however short the span, so no step across the line passes. The trace shortens
//! its steps toward the line until one is below `100 SM_EFF_ZERO` (or moves less than that),
//! and ends the curve a rounding error before the line. The trace from the other side ends
//! the same way, and one component of the intersection is returned as two curves that
//! meet on the line. An arc with no start point of its own beyond the line is not traced
//! at all.
//!
//! **What.** Only where the trace ends that way, at its last point `P`:
//! - *the line*: a `C0` knot line of either surface that `P`'s UV tangent reaches within
//!   [`CORNER_REACH`] of the distance the trace gives up at;
//! - *the corner point* `K`: `P` moved along its tangents onto the line, its parameter
//!   across the line set to the knot. `P` is a root within the tolerance and `K` is within
//!   that reach of it, so `K` is a root as `P` is (its surface points are checked to be
//!   within the tolerance of each other);
//! - *its two sides*: `K` evaluated from the side of the line the trace comes from, and
//!   from the other side. It is a corner when both are crossing points, the first has
//!   `P`'s tangent (within the angle tolerance), the second's differs from it by more than
//!   the angle tolerance (which is why no span across the line passes), and the second's
//!   UV tangent leaves the line into the other side.
//!
//! The curve then gets `K` twice, at one curve parameter: seen from the first side, ending
//! the span before it, and seen from the other side, starting the span after it. The trace
//! goes on from the second. `flush_curve` puts no span between the two, and the cubic's
//! triple knot at `K` carries the corner. The points the trace crowded toward the line are
//! dropped as far as the one span to `K` that replaces them keeps the trace's accuracy
//! (`span_kept_deviation`), within the tolerance of `K`.
//!
//! **What it leaves alone.** A step across a knot line that passes the span test is taken
//! as upstream takes it: across a line where only the parameterisation changes (the
//! sections of a loft, `G1` in the geometry) the tangent does not turn, the trace does not
//! end there, and nothing here runs. Where the trace ends for any other reason, or the two
//! sides of `K` are not such a corner, the curve ends at `P` as upstream's.
//!
//! Deviations: not upstream. No recursion.

use crate::error::{ignored, Result};
use crate::geom::vector2d::Point2;
use crate::intersect::surface_drop_lib::knot_lines::KnotLines;
use crate::intersect::surface_intersector::p1::{
    IntersectionPointType, SrfIndex, SurfaceIntersector, TsectId, TsectPnt,
};
use crate::kernel::Kernel;
use crate::math::EFF_ZERO;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::knots::Side;

/// How far ahead of a trace's last point a knot line is looked for, in units of the
/// distance the trace gives up at (`100 SM_EFF_ZERO`, scaled by the point's size as
/// `TraceCurve` scales it). Each step the trace takes toward a line it cannot cross
/// is the longest of its tries that stays before the line, tries a factor 1.5 apart, so
/// the last one leaves less than 1.5 times its own length; the reach allows for the UV
/// tangent's change over that distance and for the two exits of the trace.
pub(crate) const CORNER_REACH: f64 = 100.0;

/// The most traced points before a corner that [`SurfaceIntersector::turn_corner`] tries
/// to replace by one span to the corner. A trace gets from its first step
/// (`100 * this_approx_tol_3d`) to `100 SM_EFF_ZERO` in fewer.
const MAX_CROWDED_POINTS: usize = 128;

/// The corner [`SurfaceIntersector::corner_ahead`] finds: its point seen from the side of
/// the knot line the trace comes from, and from the side it goes on into.
#[derive(Debug, Clone)]
pub struct KnotCorner {
    /// The corner point with the tangents of the side before the line.
    pub before: TsectPnt,
    /// The same point with the tangents of the side after the line.
    pub after: TsectPnt,
}

impl SurfaceIntersector<'_> {
    /// The corner the intersection curve turns just ahead of the traced point `at`, on a
    /// `C0` knot line of a surface (module docs); `None` when there is no such line
    /// within reach or the curve turns no corner on it.
    ///
    /// The curve parameters and deviations of the two points are the caller's to set.
    ///
    /// # Errors
    ///
    /// Unported callees and cancellation; an unknown point id is
    /// [`crate::error::SolidError::InvalidInput`].
    pub(crate) fn corner_ahead(&self, k: &Kernel, at: TsectId) -> Result<Option<KnotCorner>> {
        let from = self.point(at)?;
        if from.point_type != IntersectionPointType::Crossing {
            return Ok(None);
        }
        let reach = CORNER_REACH * 100.0 * EFF_ZERO * (1.0 + from.crv_pos().max_dimension());
        let surfaces = [SrfIndex::First, SrfIndex::Second];

        // the lines the UV tangents reach, and the nearest one's distance
        let mut on_line = [[None::<(f64, f64)>; 2]; 2];
        let mut nearest: Option<f64> = None;
        for ((srf, domain), found) in surfaces.into_iter().zip(&self.uv_domains).zip(&mut on_line) {
            let Some(lines) = ignored(KnotLines::of_evaluated(k, self.surface(srf), domain))?
            else {
                continue;
            };
            let (uv, along) = (from.uv_pos(srf), from.uv_deriv(srf));
            for ((direction, x, dx), slot) in [
                (SurfParamType::U, uv.x, along.x),
                (SurfParamType::V, uv.y, along.y),
            ]
            .into_iter()
            .zip(found.iter_mut())
            {
                if dx == 0.0 {
                    continue;
                }
                for &knot in lines.knots(direction) {
                    let distance = (knot - x) / dx;
                    if (0.0..=reach).contains(&distance)
                        && slot.is_none_or(|(_, least)| distance < least)
                    {
                        *slot = Some((knot, distance));
                    }
                }
                if let Some((_, distance)) = *slot {
                    nearest = Some(nearest.map_or(distance, |least: f64| least.min(distance)));
                }
            }
        }
        let Some(step) = nearest else {
            return Ok(None);
        };

        // the corner's UV points, and each line's sides: before it the side the trace
        // comes from (the span ending at the knot when the parameter grows), after it
        // the other
        let mut uvs = [Point2::new(0.0, 0.0); 2];
        let mut sides_before = [(Side::Left, Side::Left); 2];
        let mut sides_after = [(Side::Left, Side::Left); 2];
        let mut growing = [[None::<bool>; 2]; 2];
        for (i, srf) in surfaces.into_iter().enumerate() {
            let (uv, along) = (from.uv_pos(srf), from.uv_deriv(srf));
            let ahead = uv + along * step;
            let ([on_u, on_v], Some(uv_k), Some(before), Some(after), Some(grows)) = (
                on_line.get(i).copied().unwrap_or_default(),
                uvs.get_mut(i),
                sides_before.get_mut(i),
                sides_after.get_mut(i),
                growing.get_mut(i),
            ) else {
                return Ok(None);
            };
            let side_of = |grows: bool| if grows { Side::Right } else { Side::Left };
            let (mut x, mut y) = (ahead.x, ahead.y);
            if let Some((knot, _)) = on_u {
                x = knot;
                (before.0, after.0) = (side_of(along.x > 0.0), side_of(along.x <= 0.0));
                grows[0] = Some(along.x > 0.0);
            }
            if let Some((knot, _)) = on_v {
                y = knot;
                (before.1, after.1) = (side_of(along.y > 0.0), side_of(along.y <= 0.0));
                grows[1] = Some(along.y > 0.0);
            }
            *uv_k = Point2::new(x, y);
            if !self
                .uv_domains
                .get(i)
                .is_some_and(|d| d.contains_point(*uv_k, 0.0))
            {
                return Ok(None);
            }
        }

        // the corner point from each side: a crossing point where it was put
        let evaluated = |previous: &TsectPnt, sides| -> Result<Option<TsectPnt>> {
            let mut point = TsectPnt::zeroed();
            point.point_type = IntersectionPointType::Unknown;
            let r = self.compute_point_values_on(k, uvs, &mut point, Some(previous), None, sides);
            if ignored(r)?.is_none() {
                return Ok(None);
            }
            let stayed = surfaces
                .into_iter()
                .zip(uvs)
                .all(|(srf, uv)| point.uv_pos(srf) == uv);
            let on_both = point
                .srf_pos(SrfIndex::First)
                .closer_than(self.this_approx_tol_3d, point.srf_pos(SrfIndex::Second));
            let crossing = point.point_type == IntersectionPointType::Crossing;
            Ok((stayed && on_both && crossing).then_some(point))
        };
        let Some(before) = evaluated(from, sides_before)? else {
            return Ok(None);
        };
        let Some(mut after) = evaluated(&before, sides_after)? else {
            return Ok(None);
        };

        // the first side continues the trace, the second turns away from it by more than
        // any span may turn, and leaves each line into its other side
        let Some(arrives) = ignored(from.crv_deriv().angle_between(before.crv_deriv()))? else {
            return Ok(None);
        };
        let Some(turns) = ignored(before.crv_deriv().angle_between(after.crv_deriv()))? else {
            return Ok(None);
        };
        if arrives > self.this_ang_tol_rad || turns <= self.this_ang_tol_rad {
            return Ok(None);
        }
        let leaves = surfaces.into_iter().zip(growing).all(|(srf, [u, v])| {
            let along = after.uv_deriv(srf);
            let goes_on = |grows: Option<bool>, d: f64| match grows {
                Some(true) => d > 0.0,
                Some(false) => d < 0.0,
                None => true,
            };
            goes_on(u, along.x) && goes_on(v, along.y)
        });
        if !leaves {
            return Ok(None);
        }
        // one point: the two sides' evaluations of it agree to rounding
        *after.crv_pos_mut() = before.crv_pos();
        Ok(Some(KnotCorner { before, after }))
    }

    /// Puts the corner [`SurfaceIntersector::corner_ahead`] finds ahead of the curve's last
    /// point on the curve, so that the trace goes on from it past the knot line (module
    /// docs): `true` when it did, `false` when there is no corner or the span to it does
    /// not keep the trace's accuracy (the curve is then as it was).
    ///
    /// # Errors
    ///
    /// Those of [`SurfaceIntersector::corner_ahead`], of the span test's evaluations and
    /// of the point lists.
    pub(crate) fn turn_corner(&mut self, k: &Kernel) -> Result<bool> {
        let Some((&last, earlier)) = self.curve_points.split_last() else {
            return Ok(false);
        };
        // (the point after a corner turns none: the trace would not leave it)
        if let Some(&previous) = earlier.last() {
            let (a, b) = (self.point(previous)?, self.point(last)?);
            if a.curve_parameter == b.curve_parameter && a.crv_pos() == b.crv_pos() {
                return Ok(false);
            }
        }
        let Some(KnotCorner {
            mut before,
            mut after,
        }) = self.corner_ahead(k, last)?
        else {
            return Ok(false);
        };
        let corner = before.crv_pos();
        let tol = self.this_approx_tol_3d;

        // the span that ends at the corner, from the earliest of the points crowded
        // toward the line that keeps the trace's accuracy over it
        let mut keep = self.curve_points.len();
        let mut span_deviation = None;
        let mut dropped_deviation = 0.0_f64;
        for (tried, &id) in self.curve_points.iter().rev().enumerate() {
            let start = self.point(id)?;
            let length = start.crv_pos().distance(corner);
            before.curve_parameter = start.curve_parameter + length;
            let passes = if length > 0.0 {
                match self.span_kept_deviation(k, start, &before) {
                    Ok(d) => d,
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(_) => None,
                }
            } else {
                None
            };
            let Some(deviation) = passes else {
                break;
            };
            span_deviation = Some(deviation);
            keep = self.curve_points.len() - tried;
            // the next one back would drop this point
            let crowded = start.point_type == IntersectionPointType::Crossing
                && length <= tol
                && tried < MAX_CROWDED_POINTS;
            if !crowded {
                break;
            }
            dropped_deviation = dropped_deviation.max(start.deviation);
        }

        let Some(start) = keep
            .checked_sub(1)
            .and_then(|i| self.curve_points.get(i))
            .copied()
        else {
            return Ok(false);
        };
        let start_point = self.point(start)?;
        let length = start_point.crv_pos().distance(corner);
        before.curve_parameter = start_point.curve_parameter + length;
        match span_deviation {
            Some(deviation) => {
                self.curve_points.truncate(keep);
                before.deviation = before.deviation.max(deviation).max(dropped_deviation);
                after.curve_parameter = before.curve_parameter;
                after.deviation = before.deviation;
                let id = self.alloc_point(before);
                self.add_point_to_curve(id)?;
            }
            // the last point is the corner point itself: it ends the span before
            None if length == 0.0 && keep == self.curve_points.len() => {
                after.curve_parameter = start_point.curve_parameter;
                *after.crv_pos_mut() = start_point.crv_pos();
                after.deviation = start_point.deviation;
            }
            None => return Ok(false),
        }
        let id = self.alloc_point(after);
        self.add_point_to_curve(id)?;
        Ok(true)
    }
}
