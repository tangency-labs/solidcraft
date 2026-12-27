//! The creases of a bevel round a rim with the walls turned about the rim's axis, in closed
//! form (not upstream).
//!
//! A bevel round a circular rim lies on a cone, but its sheet holds it as a net, so the general
//! intersection traced the circle where it meets a plane square to the axis or a cylinder about
//! it (100 ms a wall on a shaft with 250 grooves). On the net that circle is one of its own iso
//! curves: where every row of control points along the turn stands at one height on the axis and
//! the rows' weights are proportional, a point's height is a function of the ruling's parameter
//! alone. With the rows' heights in order it rises (or falls) throughout, by variation
//! diminishing, so the iso curve at a given height is the whole crossing. It lies on the net
//! exactly, and its distance from the wall is bounded here by what the inputs depart from that
//! picture; where the bound is over the fit asked for, the general intersection stands.
//!
//! Deviations: none (not a port). No recursion.

use crate::blend::fillet_section::station::as_b_spline;
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{Point2, Vec3};
use crate::nurbs::b_spline_surface::{BSplineSurface, IsoCurveOptions, SurfParamType};
use crate::nurbs::math::{NOW, NOZ};
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::recognise::analytic_of_form;
use crate::surface::surface::Surface;
use crate::topology::{face, Brep, FaceId};

/// The slopes of a bevel read here: less, and it runs almost along a cylinder; more, almost
/// along a plane.
const SLOPES: core::ops::RangeInclusive<f64> = 0.01..=100.0;

/// How many fits from an end of the sheet a crossing is too near it to tell from a touch.
const NEAR: f64 = 1e4;

/// The creases of sheet face `sheet` of `sheet_b` with face `f` of `fb` where the sheet is a
/// bevel's net round an axis and the face a plane square to it or a cylinder about it: at most
/// one circle, on the net and within `tol` of the face. `clipped`: the caller keeps only what
/// lies inside `f`; without it a cylinder is not read, as [`super::creases`] stops at the ends
/// of its face. `None` for anything else, left to [`super::creases`].
///
/// # Errors
/// Those of the faces' domains, the recognition and the evaluations.
pub fn turned_creases(
    k: &Kernel,
    sheet_b: &Brep,
    sheet: FaceId,
    fb: &Brep,
    f: FaceId,
    clipped: bool,
    tol: f64,
) -> Result<Option<Vec<Curve>>> {
    let (Some(bevel), Some(wall)) = (
        face::p2::surface(sheet_b, sheet)?,
        face::p2::surface(fb, f)?,
    ) else {
        return Ok(None);
    };
    // an analytic sheet has its closed forms in the intersection itself
    if AnalyticSupport::of(bevel).is_some() {
        return Ok(None);
    }
    let on = match AnalyticSupport::of(wall).map(|a| a.implicit()) {
        Some(on @ Implicit::Plane { .. }) => on,
        Some(on @ Implicit::Cone { tan_angle, .. }) if tan_angle == 0.0 && clipped => on,
        _ => return Ok(None),
    };
    let Some(net) = as_b_spline(k, bevel)? else {
        return Ok(None);
    };
    let domain = face::p2::uv_domain(sheet_b, sheet)?;
    let wall_domain = face::p2::uv_domain(fb, f)?;
    circle_on_net(k, &net, &domain, &on, (wall, &wall_domain), tol)
}

/// The parameter that is constant along the rows of `net` that each stand at one height along
/// `axis` from `origin`, and how far an iso curve there can leave its height. `None` where
/// neither direction's rows do so within `fit`, or their heights are not in order.
fn level_rows(
    net: &BSplineSurface,
    origin: Vec3,
    axis: Vec3,
    fit: f64,
) -> Result<Option<(SurfParamType, f64)>> {
    let (nu, nv, points) = net.control_points()?;
    for constant in [SurfParamType::V, SurfParamType::U] {
        let along_u = constant == SurfParamType::V;
        let (rows, columns) = if along_u { (nv, nu) } else { (nu, nv) };
        let at = |row: usize, column: usize| {
            let index = if along_u {
                column * nv + row
            } else {
                row * nv + column
            };
            let c = points.get(index)?;
            let w = if c.w == NOW { 1.0 } else { c.w };
            let z = if c.z == NOZ { 0.0 } else { c.z };
            let height = (Vec3::new(c.x, c.y, z) * (1.0 / w) - origin).dot(axis);
            (w > 0.0 && height.is_finite()).then_some((height, w))
        };
        let read = || {
            let (mut flat, mut skew) = (0.0_f64, 0.0_f64);
            let mut heights = Vec::new();
            for row in 0..rows {
                let ((h, w), (_, first)) = (at(row, 0)?, at(0, 0)?);
                for column in 1..columns {
                    let ((there, weight), (_, below)) = (at(row, column)?, at(0, column)?);
                    flat = flat.max((there - h).abs());
                    skew = skew.max((weight * first / (below * w) - 1.0).abs());
                }
                heights.push(h);
            }
            let rises = heights.windows(2).all(|p| matches!(p, [a, b] if a < b));
            let falls = heights.windows(2).all(|p| matches!(p, [a, b] if a > b));
            let reach = heights.last()? - heights.first()?;
            // a mean's weights off by `skew` move it by less than three times that of the reach
            (rows > 1 && (rises || falls)).then_some(flat + 3.0 * skew * reach.abs())
        };
        if let Some(wobble) = read().filter(|&w| w <= fit) {
            return Ok(Some((constant, wobble)));
        }
    }
    Ok(None)
}

/// [`turned_creases`] on the net, over `domain`, with the wall `on`, its surface and domain.
fn circle_on_net(
    k: &Kernel,
    net: &BSplineSurface,
    domain: &Extent2d,
    on: &Implicit,
    (wall, wall_domain): (&Surface, &Extent2d),
    fit: f64,
) -> Result<Option<Vec<Curve>>> {
    let natural = net.natural_uv_domain();
    if !(natural.contains_point(domain.min(), 0.0) && natural.contains_point(domain.max(), 0.0)) {
        return Ok(None);
    }
    let Some(found) = analytic_of_form(k, net, 0.25 * fit)? else {
        return Ok(None);
    };
    let loose = if found.exact { 0.0 } else { 0.25 * fit };
    let Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle,
    } = found.implicit
    else {
        return Ok(None);
    };
    if !SLOPES.contains(&tan_angle.abs()) {
        return Ok(None);
    }
    let Some((constant, wobble)) = level_rows(net, origin, axis, fit)? else {
        return Ok(None);
    };
    // the crossing's height on the axis, and how far the wall leaves that circle
    let (height, off) = match *on {
        Implicit::Plane { origin: at, normal } => {
            let along = normal.dot(axis);
            if along.abs() < 0.5 {
                return Ok(None);
            }
            let height = (at - origin).dot(normal) / along;
            let ring = radius + tan_angle * height;
            (height, 2.0 * normal.cross(axis).length() * ring.abs())
        }
        Implicit::Cone {
            origin: at,
            axis: w,
            radius: ring,
            ..
        } => {
            let height = (ring - radius) / tan_angle;
            let v = origin + axis * height - at;
            let aside = (v - w * v.dot(w)).length();
            (height, aside + 2.0 * w.cross(axis).length() * ring)
        }
        _ => return Ok(None),
    };
    let ring = radius + tan_angle * height;
    if !(ring > 0.0 && off <= 0.5 * fit) {
        return Ok(None);
    }
    let near = NEAR * fit;
    if matches!(on, Implicit::Cone { .. }) {
        // the face lies between the ends of its domain: a circle past them is not in it
        let end = |s: f64| -> Result<f64> {
            let p = wall.evaluate_point(k, wall_domain.evaluate(s, s))?;
            Ok((p - origin).dot(axis))
        };
        let (a, b) = (end(0.0)?, end(1.0)?);
        if height < a.min(b) - near || height > a.max(b) + near {
            return Ok(Some(Vec::new()));
        }
    }

    let range = if constant == SurfParamType::U {
        domain.u_interval()
    } else {
        domain.v_interval()
    };
    let above = |t: f64| -> Result<f64> {
        let uv = if constant == SurfParamType::U {
            Point2::new(t, domain.v_min())
        } else {
            Point2::new(domain.u_min(), t)
        };
        Ok((net.evaluate_point(uv)? - origin).dot(axis) - height)
    };
    let slant = (1.0 + tan_angle * tan_angle).sqrt();
    let (mut lo, mut hi) = (range.min(), range.max());
    let (first, last) = (above(lo)?, above(hi)?);
    let t = if first.abs() * slant <= 0.25 * fit {
        lo
    } else if last.abs() * slant <= 0.25 * fit {
        hi
    } else if first.abs() * slant <= near || last.abs() * slant <= near {
        return Ok(None);
    } else if (first > 0.0) == (last > 0.0) {
        return Ok(Some(Vec::new()));
    } else {
        loop {
            let mid = 0.5 * (lo + hi);
            if !(lo < mid && mid < hi) {
                break lo;
            }
            if (above(mid)? > 0.0) == (first > 0.0) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
    };
    let bound = off + (wobble + loose + above(t)?.abs()) * tan_angle.abs().max(1.0);
    let fits = bound <= fit;
    if !fits {
        return Ok(None);
    }
    let iso = net.create_iso_parametric_curve(
        k,
        constant,
        t,
        IsoCurveOptions {
            domain: Some(*domain),
            uv_iso_curve: false,
        },
    )?;
    Ok(Some(vec![Curve::from(iso.curve)]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{det, Point3};
    use crate::primitive::api_primitives::{create_cone_surface, create_cylinder};

    const FIT: f64 = 1e-8;

    /// The creases of a bevel's net, 4 wide at z = 0 and 10 at z = 10, with each face of a
    /// cylinder of `radius` from z = `from`, `high`, its axis `aside` from the bevel's.
    fn met(radius: f64, from: f64, high: f64, aside: f64) -> Vec<Option<Vec<Curve>>> {
        let mut k = Kernel::default();
        let cone = Surface::from(create_cone_surface(&k, Point3::ZERO, 4.0, 10.0, 10.0).unwrap());
        let net = as_b_spline(&k, &cone).unwrap().unwrap().into_owned();
        let at = Point3::new(aside, 0.0, from);
        let body = create_cylinder(&mut k, at, radius, high).unwrap();
        let domain = net.natural_uv_domain();
        body.face_list()
            .iter()
            .map(|&f| {
                let wall = face::p2::surface(&body, f).unwrap().unwrap();
                let on = AnalyticSupport::of(wall).unwrap().implicit();
                let over = face::p2::uv_domain(&body, f).unwrap();
                circle_on_net(&k, &net, &domain, &on, (wall, &over), FIT).unwrap()
            })
            .collect()
    }

    /// The heights of the circles found, each checked against the cone all round.
    fn heights(found: &[Option<Vec<Curve>>]) -> Vec<f64> {
        let k = Kernel::default();
        let mut out = Vec::new();
        for curve in found.iter().flatten().flatten() {
            let ivl = curve.natural_interval();
            let z = curve.evaluate_point(&k, ivl.min()).unwrap().z;
            for i in 0..=16 {
                let p = curve
                    .evaluate_point(&k, ivl.evaluate(f64::from(i) / 16.0))
                    .unwrap();
                assert!(
                    (p.z - z).abs() < FIT && (det::hypot(p.x, p.y) - (4.0 + 0.6 * z)).abs() < FIT
                );
            }
            out.push(z);
        }
        out.sort_by(f64::total_cmp);
        out
    }

    #[test]
    fn a_bevel_meets_the_walls_of_a_groove_in_its_own_circles() {
        // the groove's floor at 9.5, its sides at z = 9 and past the bevel at z = 12
        let found = met(9.5, 9.0, 3.0, 0.0);
        assert!(found.iter().all(Option::is_some));
        let z = heights(&found);
        assert_eq!(z.len(), 2, "{z:?}");
        assert!(
            (z[0] - 9.0).abs() < FIT && (z[1] - 5.5 / 0.6).abs() < FIT,
            "{z:?}"
        );
    }

    #[test]
    fn a_groove_the_bevel_does_not_reach_has_no_crease() {
        // the floor's circle would lie at z = 9.17, the groove runs from 2 to 3
        let found = met(9.5, 2.0, 1.0, 0.0);
        assert!(found.iter().all(Option::is_some));
        let z = heights(&found);
        assert!(
            z.len() == 2 && z[1] < 3.0 + FIT,
            "only the two sides: {z:?}"
        );
    }

    #[test]
    fn a_wall_off_the_axis_is_left_to_the_general_intersection() {
        let found = met(9.5, 9.0, 3.0, 1e-3);
        assert_eq!(found.iter().filter(|c| c.is_none()).count(), 1);
    }
}
