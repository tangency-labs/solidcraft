//! Not upstream: a face/face curve that starts where an edge touches the other face meets
//! that edge once, at the curve's end.
//!
//! Upstream: none.
//!
//! | Rust                           | Upstream |
//! |--------------------------------|----------|
//! | `contact_at_curve_end` (crate) | none     |
//!
//! A circle that runs past a plane, or a line past a cylinder or a cone, by no more than the
//! contact tolerance touches it at one point (docs/booleans.md §6), and where one of the two
//! ends between the crossings that point is its end. The curve in which the two faces meet
//! then starts at the touch too (`ellipse_trim_intervals_in_contact`, `surface/cone/p2.rs`).
//! It runs beside the edge from there and crosses it at the old crossing, up to `2√(2rδ)` on
//! for the overlap δ and the circle's radius r. That crossing is part of the one contact: a
//! point there gave the curve a vertex which the edges, read as touching, do not have (1e-4
//! from the touch at r = 5 and δ = 1e-9). With an edge on one side of the contact that ends
//! at the touch and one on the other side that runs on past it, the two sides got different
//! vertices, and the result was a wrong solid.
//!
//! Such a point is moved to the curve's end, where
//! - the edge touches the other face by the contact rule ([`touch_chord`], read from their
//!   exact overlap), and the point is no farther from the curve's end than that overlap puts
//!   the two crossings apart, so an exact tangency elsewhere on the curve stays where it is;
//! - the curve's end lies on the edge within the contact tolerance;
//! - the curve's stretch from the point to its end and the edge's beside it are proved within
//!   the tolerance the point was found at of each other: a bound over the whole stretch,
//!   never samples ([`arc_beside_line`], [`coincidence_bound`]).
//!
//! A range stays as it is, and so do a point at a vertex of the edge and a point for which both
//! ends of the curve are proved. A straight side that a loft stores as a spline is read as its
//! line (`BSplineCurve::as_line_segment`).
//!
//! Deviations: not upstream.

use super::p1::CurveClassification;
use super::p9::BoundaryEdge;
use crate::boolean::api_brep::coincidence_bound;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::solution_array::{Solution, SolutionType};
use crate::geom::tol::{contact_reach, contact_tol_3d, within_contact_tol};
use crate::geom::vector3d::Point3;
use crate::intersect::point_class::{ClassGeometry, ClassObject};
use crate::kernel::Kernel;
use crate::math::{det, max2, min2, EFF_ZERO_SQRT};
use crate::surface::implicit::AnalyticSupport;

/// How far apart the two crossings of the edge's curve with the other face's surface
/// `support` are, where the two overlap past touching by no more than the contact tolerance:
/// a circle and a plane that it leans on, or a line and a cylinder or a cone that it crosses
/// square to the axis. That is the chord `2 √(δ (2r - δ))` of the overlap δ, zero where the
/// two only touch or miss. `None` for any other pair and for a deeper overlap.
///
/// A circle's points reach `r |n × a|` to either side of its centre across a plane of normal
/// `n`, `a` the circle's axis, so in the circle's own plane it overlaps the plane by
/// `r - |d| / |n × a|` for the centre's distance d. A line square to the axis stays at one
/// height, where the section is a circle of radius R, and overlaps it by R less its distance
/// from the axis. Overlaps are read by [`within_contact_tol`] on both sides of touching.
fn touch_chord(k: &Kernel, support: &AnalyticSupport, curve: &Curve) -> Option<f64> {
    let contact = contact_tol_3d(k);
    let chord = |overlap: f64, radius: f64, size: f64| {
        within_contact_tol(overlap.abs(), contact, size)
            .then(|| 2.0 * max2(overlap * (2.0 * radius - overlap), 0.0).sqrt())
    };
    match (support, curve.kind()) {
        (AnalyticSupport::Plane { placement, .. }, CurveKind::Ellipse(e)) if e.is_circle() => {
            let centre = e.position().origin();
            let across = placement.z_axis().cross(e.position().z_axis()).length();
            let off = (centre - placement.origin()).dot(placement.z_axis()).abs();
            let radius = e.x_radius();
            if across <= EFF_ZERO_SQRT {
                return None;
            }
            chord(
                radius - off / across,
                radius,
                centre.max_dimension() + radius,
            )
        }
        (
            AnalyticSupport::Cylinder { placement, .. } | AnalyticSupport::Cone { placement, .. },
            CurveKind::Line(line),
        ) => {
            let axis = placement.z_axis();
            let along = line.line_vector().unitize().ok()?;
            if along.dot(axis).abs() > EFF_ZERO_SQRT {
                return None;
            }
            let from_origin = line.line_point() - placement.origin();
            let height = from_origin.dot(axis);
            let radius = match support {
                AnalyticSupport::Cone {
                    base_radius,
                    semi_angle_deg,
                    ..
                } => base_radius + height * det::tan(semi_angle_deg.to_radians()),
                AnalyticSupport::Cylinder { radius, .. } => *radius,
                _ => return None,
            };
            let distance = from_origin.dot(along.cross(axis)).abs();
            let size = placement.origin().max_dimension() + height.abs() + radius.abs();
            chord(radius.abs() - distance, radius.abs(), size)
        }
        _ => None,
    }
}

/// A bound on the distance between the ellipse of `a` over its interval and the line of `b`
/// over its own (their Hausdorff distance), or the other way round; `None` for another pair,
/// or where the ellipse's angles are not in closed form.
///
/// The ellipse's point at the angle θ has a second derivative no longer than its larger
/// radius R, so over an interval of length Δ it stays within `R Δ² / 8` of the chord between
/// its ends at the same fraction of the interval (the error of linear interpolation). The
/// chord and the line's segment are within the larger of the distances between their ends
/// of each other at equal fractions, with the ends paired either way round. The ends are
/// computed to a few roundings of the curves' size, which [`contact_reach`]'s allowance
/// covers.
fn arc_beside_line(
    k: &Kernel,
    a: (&Curve, &Extent1d),
    b: (&Curve, &Extent1d),
) -> Result<Option<f64>> {
    let ((arc, on_arc), (line, on_line)) = match (a.0.kind(), b.0.kind()) {
        (CurveKind::Ellipse(_), CurveKind::Line(_)) => (a, b),
        (CurveKind::Line(_), CurveKind::Ellipse(_)) => (b, a),
        _ => return Ok(None),
    };
    let CurveKind::Ellipse(ellipse) = arc.kind() else {
        return Ok(None);
    };
    let (from, from_exact) = ellipse.convert_t_from_nurbs_to_step_exact(k, on_arc.min())?;
    let (to, to_exact) = ellipse.convert_t_from_nurbs_to_step_exact(k, on_arc.max())?;
    if !(from_exact && to_exact) {
        return Ok(None);
    }
    let turn = (to - from).abs().to_radians();
    let radius = max2(ellipse.x_radius().abs(), ellipse.y_radius().abs());
    let ends = |c: &Curve, i: &Extent1d| -> Result<[Point3; 2]> {
        Ok([c.evaluate_point(k, i.min())?, c.evaluate_point(k, i.max())?])
    };
    let [a0, a1] = ends(arc, on_arc)?;
    let [b0, b1] = ends(line, on_line)?;
    let along = max2(a0.distance(b0), a1.distance(b1));
    let across = max2(a0.distance(b1), a1.distance(b0));
    let size = ellipse.position().origin().max_dimension() + radius;
    let bound = contact_reach(min2(along, across) + radius * turn * turn / 8.0, size);
    Ok(bound.is_finite().then_some(bound))
}

/// The contact at an end of the classified face/face curve `source` (handle `source_handle`)
/// that `solution`, a single point of the curve on `edge`, is part of (see the module docs):
/// `Some` point to take its place, `None` to keep it. `tolerance` is the intersection
/// tolerance the solution was found at.
///
/// # Errors
///
/// Those of the curves' evaluations and of the projection onto the edge.
pub(crate) fn contact_at_curve_end<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    cc: &CurveClassification<O>,
    source: &Curve,
    source_handle: O,
    edge: &BoundaryEdge<O>,
    solution: &Solution<O>,
    tolerance: f64,
) -> Result<Option<Solution<O>>> {
    if edge.seam.is_some()
        || cc.own_edge().is_some()
        || solution.solution_type != SolutionType::SingleValue
    {
        return Ok(None);
    }
    let (Some((support, _)), Some(target)) =
        (cc.native_foreign_support(), geometry.curve(edge.curve))
    else {
        return Ok(None);
    };
    if core::ptr::eq(target, source) {
        return Ok(None);
    }
    // a loft's straight side is a spline of the loft's degree, over the same parameters
    let straight = match target.kind() {
        CurveKind::BSpline(spline) => spline.as_line_segment()?.map(Curve::from),
        _ => None,
    };
    let target = straight.as_ref().unwrap_or(target);
    let Some(chord) = touch_chord(k, support, target) else {
        return Ok(None);
    };
    // which parameter is the curve's and which the edge's
    let (ci, ei) = match (solution.objects.first(), solution.objects.get(1)) {
        (Some(&Some(s)), Some(&Some(t))) if s == source_handle && t == edge.curve => (0, 1),
        (Some(&Some(t)), Some(&Some(s))) if s == source_handle && t == edge.curve => (1, 0),
        _ => return Ok(None),
    };
    let (c, e) = (solution.start.param(ci)?, solution.start.param(ei)?);
    let at = source.evaluate_point(k, c)?;
    // a point at a vertex of the edge is that vertex
    let edge_ends = [edge.interval.min(), edge.interval.max()];
    let mut end_points = [at; 2];
    for (point, t) in end_points.iter_mut().zip(edge_ends) {
        *point = target.evaluate_point(k, t)?;
        if point.distance(at) <= contact_reach(0.0, at.max_dimension()) {
            return Ok(None);
        }
    }
    let closed =
        end_points[0].distance(end_points[1]) <= contact_reach(0.0, end_points[0].max_dimension());
    let interval = cc.interval();
    let mut contact = None;
    for c_end in [interval.min(), interval.max()] {
        let end = source.evaluate_point(k, c_end)?;
        let size = max2(at.max_dimension(), end.max_dimension());
        if end.distance(at) <= contact_reach(0.0, size) {
            return Ok(None); // the contact at the end itself
        }
        // the touch lies between the crossings, or past one by the contact tolerance, and the
        // point was found within its own: a point farther off is no crossing of this overlap
        // (an exact touch has none)
        if end.distance(at) > chord + tolerance + contact_reach(contact_tol_3d(k), size) {
            continue;
        }
        let on_edge = target.drop_point(
            k,
            &edge.interval,
            end,
            None,
            0.0,
            None,
            SolverOperation::Minimize,
        )?;
        if !(on_edge.success && within_contact_tol(on_edge.distance, contact_tol_3d(k), size)) {
            continue;
        }
        // on the seam of a closed edge both of its ends are the point: the one on this side
        let e_end = if closed && edge_ends.contains(&on_edge.parameter) {
            let [lo, hi] = edge_ends;
            if e - lo <= hi - e {
                lo
            } else {
                hi
            }
        } else {
            on_edge.parameter
        };
        let beside_c = Extent1d::from_min_max(min2(c, c_end), max2(c, c_end));
        let beside_e = Extent1d::from_min_max(min2(e, e_end), max2(e, e_end));
        let bound = match arc_beside_line(k, (source, &beside_c), (target, &beside_e))? {
            Some(bound) => Some(bound),
            None => coincidence_bound(source, &beside_c, target, &beside_e),
        };
        // (a NaN bound proves nothing)
        if !bound.is_some_and(|b| b <= tolerance) {
            continue;
        }
        if contact.is_some() {
            return Ok(None); // the curve runs along the edge from end to end
        }
        contact = Some((c_end, e_end, on_edge.distance));
    }
    let Some((c_end, e_end, distance)) = contact else {
        return Ok(None);
    };
    let mut moved = *solution;
    *moved.start.param_mut(ci)? = c_end;
    *moved.start.param_mut(ei)? = e_end;
    moved.start.solution_value = distance;
    moved.end = moved.start;
    Ok(Some(moved))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::curve::ellipse::{Ellipse, EllipseOptions};
    use crate::curve::line::{BoundedLineOptions, Line};
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::math::Vec3;

    fn arc(k: &Kernel, r: f64, degrees: f64) -> Curve {
        Curve::from(
            Ellipse::new_circle(
                k,
                Vec3::ZERO,
                Vec3::X,
                Vec3::Y,
                Extent1d::from_min_max(0.0, degrees),
                r,
                &EllipseOptions::default(),
            )
            .unwrap(),
        )
    }

    fn line(from: Point3, to: Point3) -> Curve {
        Curve::from(Line::bounded(
            from,
            to - from,
            &Extent1d::from_min_max(0.0, 1.0),
            &BoundedLineOptions {
                scale: (to - from).length(),
                ..BoundedLineOptions::default()
            },
        ))
    }

    /// An arc of radius 50 over half a degree and the segment between its ends: their
    /// distance is the sagitta, `50 (1 - cos 0.25°)`, and the bound `50 Δ² / 8` is that to
    /// fourth order.
    #[test]
    fn an_arc_and_its_chord_are_bounded_by_the_sagitta() {
        let k = Kernel::default();
        let a = arc(&k, 50.0, 0.5);
        let ia = a.natural_interval();
        let (p, q) = (
            a.evaluate_point(&k, ia.min()).unwrap(),
            a.evaluate_point(&k, ia.max()).unwrap(),
        );
        let sagitta = 50.0 * (1.0 - det::cos(0.25_f64.to_radians()));
        for chord in [line(p, q), line(q, p)] {
            let ic = chord.natural_interval();
            for pair in [((&a, &ia), (&chord, &ic)), ((&chord, &ic), (&a, &ia))] {
                let bound = arc_beside_line(&k, pair.0, pair.1).unwrap().unwrap();
                assert!(bound >= sagitta && bound < sagitta * 1.001, "{bound:e}");
            }
        }
        assert!(arc_beside_line(&k, (&a, &ia), (&a, &ia)).unwrap().is_none());
    }

    /// A circle of radius 50 and a plane leaning 1 in 10 over it, and a line across a
    /// cylinder and a cone of radius 50 at its height: a touch while they overlap or miss by
    /// up to 1e-5 in the plane of the circle, not beyond, and never for a line that runs
    /// along the axis or for a plane square to the circle's axis.
    #[test]
    fn an_overlap_within_the_contact_tolerance_touches() {
        let k = Kernel::default();
        let placement = |o: Point3, x: Vec3, y: Vec3| {
            Axis2Placement::new(o, x.unitize().unwrap(), y.unitize().unwrap())
        };
        let round = [
            AnalyticSupport::Cylinder {
                placement: placement(Vec3::ZERO, Vec3::X, Vec3::Y),
                radius: 50.0,
            },
            // radius 40 at the origin and 50 at z = 10
            AnalyticSupport::Cone {
                placement: placement(Vec3::ZERO, Vec3::X, Vec3::Y),
                base_radius: 40.0,
                semi_angle_deg: 45.0,
            },
        ];
        // the chord of an overlap of 9e-6: 2 √(9e-6 (100 - 9e-6)) = 0.06 to 3e-9
        for (overlap, expected) in [
            (0.0, Some(0.0)),
            (9e-6, Some(0.06)),
            (-9e-6, Some(0.0)),
            (1.1e-5, None),
            (-1.1e-5, None),
            (1.0, None),
        ] {
            let same = |found: Option<f64>| match (found, expected) {
                (Some(a), Some(b)) => (a - b).abs() < 1e-5,
                (a, b) => a.is_none() && b.is_none(),
            };
            let x = 50.0 - overlap;
            let plane = AnalyticSupport::Plane {
                placement: placement(Vec3::new(x, 0.0, 0.0), Vec3::Y, Vec3::new(-1.0, 0.0, 10.0)),
                uv_scale: crate::geom::vector2d::Vec2::new(1.0, 1.0),
                domain: crate::geom::extent2d::Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0),
            };
            assert!(
                same(touch_chord(&k, &plane, &arc(&k, 50.0, 90.0))),
                "{overlap:e}"
            );
            let across = line(Vec3::new(x, -20.0, 10.0), Vec3::new(x, 20.0, 10.0));
            let along = line(Vec3::new(x, 0.0, 0.0), Vec3::new(x, 0.0, 20.0));
            for support in &round {
                assert!(same(touch_chord(&k, support, &across)), "{overlap:e}");
                assert!(touch_chord(&k, support, &along).is_none());
            }
        }
        let flat = AnalyticSupport::Plane {
            placement: placement(Vec3::ZERO, Vec3::X, Vec3::Y),
            uv_scale: crate::geom::vector2d::Vec2::new(1.0, 1.0),
            domain: crate::geom::extent2d::Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0),
        };
        assert!(touch_chord(&k, &flat, &arc(&k, 50.0, 90.0)).is_none());
    }
}
