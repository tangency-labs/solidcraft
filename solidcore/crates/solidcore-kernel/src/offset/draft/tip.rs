//! Not upstream (solidcraft#38627): a cylinder or cone drafted until one end of it is a point.
//!
//! An angle typed for that end is a rounded number, so the radius it leaves there is not 0 but a
//! rounding of it, above or below. Such a rim is no edge a body can hold, being shorter than its
//! tolerance, and below 0 there is no cone at all. Which of them came out went by the last digits
//! of the angle and of the part's place.

use super::definition::{cone_draft, cone_edit, Draft};
use crate::geom::certified::above;
use crate::kernel::Kernel;
use crate::math::{det, max2, min2, Point3, Vec3};
use crate::nurbs::b_spline_curve::ControlPointForm;
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::surface::cone::Cone;
use crate::Result;

/// A control point of a net: its indices, its place and its weight.
struct Row {
    at: (usize, usize),
    point: Point3,
    weight: f64,
    /// Its height along the pull, from the hinge circle's centre.
    height: f64,
}

/// The control points of `net`, with their heights along the unit `up` from `from`.
fn rows(net: &BSplineSurface, from: Point3, up: Vec3) -> Result<Vec<Row>> {
    let mut all = Vec::new();
    for i in 0..net.number_control_points(SurfParamType::U) {
        for j in 0..net.number_control_points(SurfParamType::V) {
            let (point, weight) = net.control_point(ControlPointForm::EuclideanRational, i, j)?;
            all.push(Row {
                at: (i, j),
                point,
                weight,
                height: (point - from).dot(up),
            });
        }
    }
    Ok(all)
}

impl Cone {
    /// The face on this cone or cylinder drafted by `draft` as [`Cone::drafted_about_plane`]
    /// drafts it, but closed to a point exactly at an end where that leaves a radius within
    /// `reach` of 0, with the draft that does so. That draft's angle differs from `draft`'s by
    /// what takes the end's radius to 0, so with R0 the radius on the neutral plane and h the
    /// end's height above it, the slope is `-R0 / h`. The radius law is affine in the height and
    /// both pass through the hinge circle, so between the hinge and that end no point moves by
    /// more than `reach`.
    ///
    /// Where no end comes that near a point, the cone `draft` itself gives. Its numbers are the
    /// draft's own on the edited net, proved there, and no circle is fitted to its ends: far from
    /// the origin a small end's fit is all rounding, and [`Cone::drafted_about_plane`], which
    /// reads the ends back, refuses it.
    ///
    /// `None` where both ends come that near a point, where this cone, its hinge circle or a
    /// control point between the ends does, or where the cone closes between them.
    ///
    /// # Errors
    ///
    /// Those of [`cone_draft`], of the net's queries and of the construction that are no operation
    /// failure (`SolidError::is_operation_failure`); one that is gives `None`.
    pub fn drafted_on_its_net(
        &self,
        k: &Kernel,
        outward: bool,
        draft: &Draft,
        reach: f64,
    ) -> Result<Option<(Self, Draft)>> {
        let Ok(mut d) = cone_draft(self, outward, draft)? else {
            return Ok(None);
        };
        if !above(d.r0, reach) {
            return Ok(None);
        }
        let net = rows(self.rev.base(), d.centre, d.along)?;
        // the two ends of the net along the pull
        let low = net.iter().fold(f64::INFINITY, |m, r| min2(m, r.height));
        let high = net.iter().fold(f64::NEG_INFINITY, |m, r| max2(m, r.height));
        let closes = |h: f64| (d.r0 + h * d.turned).abs() <= reach;
        let tip = match (closes(low), closes(high)) {
            (true, true) => return Ok(None),
            (true, false) => Some(low),
            (false, true) => Some(high),
            (false, false) => None,
        };
        let mut closed = *draft;
        if let Some(tip) = tip {
            // `turned` is `tan(atan(slope) - lean angle)` ([`cone_draft`]), solved for the angle
            closed.angle = d.lean * (det::atan(d.slope) - det::atan(-d.r0 / tip));
            d = match cone_draft(self, outward, &closed)? {
                Ok(d) => d,
                Err(_) => return Ok(None),
            };
        }
        let mut form = self.rev.base().copy();
        for r in net {
            let was = if self.is_cylinder() {
                d.r0
            } else {
                self.radius(d.v0 + r.height * d.sense)
            };
            if !above(was, reach) {
                return Ok(None);
            }
            let moved = match tip {
                Some(tip) if (r.height - tip).abs() <= reach => d.centre + d.along * tip,
                _ => {
                    let now = d.r0 + r.height * d.turned;
                    if !above(now, reach) {
                        return Ok(None);
                    }
                    let foot = d.centre + d.along * r.height;
                    foot + (r.point - foot) * (now / was)
                }
            };
            let ((i, j), euclidean) = (r.at, ControlPointForm::EuclideanRational);
            if cone_edit(form.set_control_point(euclidean, i, j, moved, r.weight))?.is_err() {
                return Ok(None);
            }
        }
        match self.drafted_on_source_axis(k, form, d) {
            Ok(cone) => Ok(Some((cone, closed))),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(None),
        }
    }

    /// The point one end of this cone's net is, for a cone with its tip; `None` for any other.
    ///
    /// # Errors
    ///
    /// Those of the net's queries.
    pub fn tip(&self) -> Result<Option<Point3>> {
        let net = self.rev.base();
        let last = |along| net.number_control_points(along).saturating_sub(1);
        let (nu, nv) = (last(SurfParamType::U), last(SurfParamType::V));
        let one_point = |ends: &mut dyn Iterator<Item = (usize, usize)>| -> Result<Option<Point3>> {
            let mut first: Option<Point3> = None;
            for (i, j) in ends {
                let (p, _) = net.control_point(ControlPointForm::EuclideanRational, i, j)?;
                if *first.get_or_insert(p) != p {
                    return Ok(None);
                }
            }
            Ok(first)
        };
        for ends in [
            &mut (0..=nu).map(|i| (i, 0_usize)) as &mut dyn Iterator<Item = (usize, usize)>,
            &mut (0..=nu).map(|i| (i, nv)),
            &mut (0..=nv).map(|j| (0, j)),
            &mut (0..=nv).map(|j| (nu, j)),
        ] {
            if let Some(tip) = one_point(ends)? {
                return Ok(Some(tip));
            }
        }
        Ok(None)
    }
}
