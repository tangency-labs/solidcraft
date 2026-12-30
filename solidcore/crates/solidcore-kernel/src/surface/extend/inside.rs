//! A rectangle of a surface grown past a side that lies inside the surface
//! ([`Surface::grown_from_inside`]).
//!
//! A wall cut across keeps its surface, so past the cut the surface is still there: extending the
//! face again first takes back what the cut left, then runs on past the surface's own end. On a
//! wall drawn square on a sketch and extruded ([`super::uniform`]) both are the same thing, the
//! side moved along the drawn curve: unrolled the wall is flat and the side a straight line, so
//! the side moved one distance is again a line of the surface, the one whose arc length from it is
//! that distance. No geodesic has to be marched to find it.
//!
//! Told only where the whole of the wall is square to within what is asked, the rest of the
//! surface and the new part together; the arc length is enclosed ([`Surface::length_across_side`],
//! [`Curve::find_parameter_at_arc_length_within`]).
//!
//! Not upstream. Deviations: none (no upstream counterpart). No recursion.

use super::uniform::{columns, off_square};
use super::{Continuity, Extended, Local, REL, STOP};
use crate::blend::fillet_section::station::as_b_spline;
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::nurbs::b_spline_surface::{IsoCurveOptions, SurfParamType};
use crate::surface::side::BoxSide;
use crate::surface::surface::Surface;

/// A rectangle grown past a side inside its surface ([`Surface::grown_from_inside`]).
#[derive(Debug, Clone)]
pub struct GrownInside {
    /// The surface the grown rectangle is on, with the source's parameters: the source, or the
    /// source continued.
    pub surface: Surface,
    /// The grown rectangle: the one given with its side moved.
    pub rect: Extent2d,
    /// The extension of the source, where the distance runs past its end.
    pub past: Option<Extended>,
}

/// The most steps [`Surface::side_through`] takes to a point's parameters: each squares how far off
/// the last was, so a start within the surface's own bend of the point needs four or five.
const FOOT_STEPS: usize = 16;
/// The last step's length (mm) that ends it: the next would be its square.
const FOOT_STOP: f64 = 1e-9;
/// How far off a square extrusion ([`off_square`]), as a share of its size, a drawn wall may be and
/// still be asked whether it grows from inside ([`Surface::may_grow_from_inside`]): far more than
/// the rounding of a net that was turned, or written to eight digits, and far less than a wall
/// drawn to lean. It lets nothing through that is not proved to the bound asked.
const NEARLY_SQUARE: f64 = 1e-5;

/// The net of a drawn wall seen from a side, and the drawn curves in it: its rows of points along
/// the way it bends, in their order along its rulings.
type Drawn = (Local, Vec<Vec<Vec3>>);

/// `answer`, or none for a failure that is not a stop asked for: here a question that has no
/// answer leaves the face to the way that asks fewer.
fn answered<T>(answer: Result<T>) -> Result<Option<T>> {
    match answer {
        Ok(x) => Ok(Some(x)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

impl Surface {
    /// The part of `trims` on the surface's own box ([`Self::natural_uv_domain_with_nurb`]);
    /// `None` where they are apart.
    ///
    /// # Errors
    /// Those of reading the surface's box.
    pub fn trims_on_own_box(&self, k: &Kernel, trims: &Extent2d) -> Result<Option<Extent2d>> {
        let own = self.natural_uv_domain_with_nurb(k)?;
        if trims.are_disjoint(&own, 0.0) {
            return Ok(None);
        }
        trims.intersect(&own).map(Some)
    }

    /// `rect` with its side `side` moved to run through `on`, a point of the surface beside that
    /// side's middle: the side's parameter is the point's own, found by Newton's steps from the
    /// middle. `None` where they do not settle, or the rectangle would be left with no width.
    ///
    /// The box of a face's trims is the box of curves fitted to its edges in the parameters, and
    /// of their control points: where an edge was cut on a wall turned out of the axes, it
    /// reaches past the edge by what the fit left. The edge itself says where it is.
    ///
    /// # Errors
    ///
    /// Those of reading the surface's box, and a stop asked for.
    pub fn side_through(
        &self,
        k: &Kernel,
        rect: &Extent2d,
        side: BoxSide,
        on: Point3,
    ) -> Result<Option<Extent2d>> {
        let natural = self.natural_uv_domain_with_nurb(k)?;
        let mut at = natural.clamp_point(side.point(rect, 0.5));
        let mut settled = false;
        for _ in 0..FOOT_STEPS {
            let ways = self.evaluate_1st_derivatives(k, at, true, true);
            let Some((p, du, dv)) = answered(ways)? else {
                return Ok(None);
            };
            let off = on - p;
            let (uu, uv, vv) = (du.dot(du), du.dot(dv), dv.dot(dv));
            let (ou, ov) = (off.dot(du), off.dot(dv));
            let area = uu * vv - uv * uv;
            if !(area.is_finite() && area > 0.0) {
                return Ok(None);
            }
            let next = natural.clamp_point(Point2::new(
                at.x + (vv * ou - uv * ov) / area,
                at.y + (uu * ov - uv * ou) / area,
            ));
            let moved = (du * (next.x - at.x) + dv * (next.y - at.y)).length();
            at = next;
            if moved <= FOOT_STOP {
                settled = true;
                break;
            }
        }
        if !settled {
            return Ok(None);
        }
        let to = if side.is_u() { at.x } else { at.y };
        let moved = side.extended_box(rect, &Extent2d::from_bounds(to, to, to, to));
        let (lo, hi) = (moved.min(), moved.max());
        Ok((lo.x < hi.x && lo.y < hi.y).then_some(moved))
    }

    /// Whether [`Surface::grown_from_inside`] can hold to `within` for some rectangle, told from
    /// the surface alone: a surface square one way to the other exactly, or a drawn wall that is
    /// nearly so. A wall turned out of the axes had each of its points rounded where it was put,
    /// so it is square only to its last digits; how far off it is, and whether that will do, is
    /// decided there and not here. Where this is `false` that is `None` for every rectangle:
    /// what is measured here is the part of `Surface::off_square_from` that no rectangle
    /// changes, and it is held to `within` or to `1e-5` of the wall's size, whichever is more.
    ///
    /// # Errors
    ///
    /// Those of reading the surface's B-spline form.
    pub fn may_grow_from_inside(&self, k: &Kernel, within: f64) -> Result<bool> {
        if !self.is_free_or_extruded() {
            return Ok(false);
        }
        // (square one way is square the other)
        if self.distance_is_uniform(k, BoxSide::UMin, Continuity::Natural)?
            || self.distance_is_uniform(k, BoxSide::VMin, Continuity::Natural)?
        {
            return Ok(true);
        }
        // (from each side: which curve is the first, and where it starts, are the side's)
        for side in BoxSide::ALL {
            let Some((_, curves)) = self.drawn_curves(k, side)? else {
                return Ok(false);
            };
            let Some(&from) = curves.first().and_then(|c| c.first()) else {
                return Ok(false);
            };
            let size = curves
                .iter()
                .flatten()
                .fold(0.0_f64, |size, p| size.max((*p - from).length()));
            let near = within.max(NEARLY_SQUARE * size);
            if off_square(&curves, &[]).is_some_and(|off| off <= near) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The surface as a drawn wall seen from `side`; `None` where it is none
    /// ([`Surface::is_drawn_wall`]).
    fn drawn_curves(&self, k: &Kernel, side: BoxSide) -> Result<Option<Drawn>> {
        if !self.is_drawn_wall(k)? {
            return Ok(None);
        }
        let Some(form) = as_b_spline(k, self)? else {
            return Ok(None);
        };
        let Some(net) = form
            .gw_nurb()
            .and_then(|net| Local::of(net, side).ok())
            .and_then(|net| net.unweighted(0))
        else {
            return Ok(None);
        };
        let rows: Vec<Vec<Vec3>> = net
            .rows
            .iter()
            .map(|r| r.iter().map(|h| Vec3::new(h[0], h[1], h[2])).collect())
            .collect();
        let curves = if net.q == 1 { rows } else { columns(&rows) };
        Ok(Some((net, curves)))
    }

    /// The rectangle `rect` of this surface's parameters with side `side`, which lies inside the
    /// surface, moved `distance` outward along it: within the surface, or past its end on the
    /// surface continued naturally by what is left. Every point of the side moves the distance
    /// across the surface, and the sides beside it run on along geodesics, to `within` (the
    /// distance itself to that or to the `1e-9` of it an extension is made to, whichever is more).
    ///
    /// `None` where that is not proved, or the side is already the surface's end
    /// ([`Surface::can_extend_rectangular_side_within`] is for those).
    ///
    /// # Errors
    ///
    /// Those of reading the surface's B-spline form and box, and a stop asked for.
    pub fn grown_from_inside(
        &self,
        k: &Kernel,
        rect: &Extent2d,
        side: BoxSide,
        distance: f64,
        within: f64,
    ) -> Result<Option<GrownInside>> {
        let asked = distance.is_finite() && distance > 0.0 && within > 0.0;
        if !asked || !self.is_free_or_extruded() {
            return Ok(None);
        }
        let natural = self.natural_uv_domain_with_nurb(k)?;
        let inside = rect.is_contained_by(&natural, 0.0)
            && rect.min().x < rect.max().x
            && rect.min().y < rect.max().y;
        if !inside || side.at(rect) == side.at(&natural) {
            return Ok(None);
        }
        let exact = self.distance_is_uniform(k, side, Continuity::Natural)?;
        let off = if exact {
            0.0
        } else {
            match self.off_square_from(k, rect, side)? {
                Some(off) if off < within => off,
                _ => return Ok(None),
            }
        };
        let near = within.max(STOP * distance);
        let Some(left) = answered(self.length_across_side(k, rect, side, REL))? else {
            return Ok(None);
        };
        if !left.converged {
            return Ok(None);
        }
        let left = left.enclosure;
        if left.upper - left.lower > near {
            return Ok(None);
        }
        let whole = side.extended_box(rect, &natural);
        let on_this = |rect: Extent2d| {
            Some(GrownInside {
                surface: self.clone(),
                rect,
                past: None,
            })
        };
        if distance < left.lower {
            let to = self.parameter_from(k, rect, side, distance, 0.5 * near)?;
            return Ok(to.and_then(|to| {
                let end = Extent2d::from_bounds(to, to, to, to);
                on_this(side.extended_box(rect, &end))
            }));
        }
        if distance <= left.upper {
            return Ok(on_this(whole));
        }
        let rest = distance - left.mid();
        let made = self.extended_by_distance(k, &whole, side, Continuity::Natural, rest);
        let Some(made) = answered(made)? else {
            return Ok(None);
        };
        let Some(made) = made else {
            // what is left is shorter than the surface's end can be told from
            return Ok(if rest <= near { on_this(whole) } else { None });
        };
        if !(exact || made.uniform_within(k, side, within - off)?) {
            return Ok(None);
        }
        let end = made.surface.natural_uv_domain_with_nurb(k)?;
        Ok(Some(GrownInside {
            surface: made.surface.clone(),
            rect: side.extended_box(rect, &end),
            past: Some(made),
        }))
    }

    /// How far this surface is from one square extrusion, over all of it, as the side `side` of
    /// `rect` grows on it ([`off_square`]). `None` for a surface that is no drawn wall.
    fn off_square_from(&self, k: &Kernel, rect: &Extent2d, side: BoxSide) -> Result<Option<f64>> {
        let Some((net, curves)) = self.drawn_curves(k, side)? else {
            return Ok(None);
        };
        if net.q != 1 {
            return Ok(off_square(&curves, &[]));
        }
        // the ways the curves leave the side: at each knot along it, and so, between them, at every
        // point of it (the rulings are straight from knot to knot). Read outward: where the side
        // lies on a joint of the curve, on the span past it (`true`: the one that starts there)
        let from = side.at(rect);
        let mut leaving = Vec::new();
        for (i, &at) in net.across.iter().enumerate() {
            if i > 0 && net.across.get(i - 1) == Some(&at) {
                continue;
            }
            let uv = if side.is_u() {
                Point2::new(from, at)
            } else {
                Point2::new(at, from)
            };
            let (u_on, v_on) = if side.is_u() {
                (side.is_high(), true)
            } else {
                (true, side.is_high())
            };
            let ways = self.evaluate_1st_derivatives(k, uv, u_on, v_on);
            let Some((_, du, dv)) = answered(ways)? else {
                return Ok(None);
            };
            leaving.push(if side.is_u() { du } else { dv });
        }
        Ok(off_square(&curves, &leaving))
    }

    /// The parameter `distance` outward from side `side` of `rect` along the surface, at the
    /// side's middle, to `accuracy` of arc length; none where it is not found to that.
    fn parameter_from(
        &self,
        k: &Kernel,
        rect: &Extent2d,
        side: BoxSide,
        distance: f64,
        accuracy: f64,
    ) -> Result<Option<f64>> {
        let Some(form) = as_b_spline(k, self)? else {
            return Ok(None);
        };
        let middle = side.point(rect, 0.5);
        let (held, fixed, from) = if side.is_u() {
            (SurfParamType::V, middle.y, middle.x)
        } else {
            (SurfParamType::U, middle.x, middle.y)
        };
        let iso = form.create_iso_parametric_curve(k, held, fixed, IsoCurveOptions::default());
        let Some(iso) = answered(iso)? else {
            return Ok(None);
        };
        let curve = Curve::from(iso.curve);
        let along = if side.is_high() { distance } else { -distance };
        let found = curve.find_parameter_at_arc_length_within(k, from, along, accuracy);
        let Some((found, bound)) = answered(found)? else {
            return Ok(None);
        };
        let to = found.end_param;
        let outward = if side.is_high() { to > from } else { to < from };
        // (a bound past the accuracy asked is the resolution running out: not proved)
        Ok((outward && !found.past_end && bound <= accuracy).then_some(to))
    }
}
