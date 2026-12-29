//! Analytic cone/cylinder intersections with planes and other cones.
//!
//! Upstream: `source/SMLib/src/SmCone.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`Cone::intersect_with_plane`] | `SmCone::IntersectWithPlane` |
//! | [`Cone::intersect_with_cone`] | `SmCone::IntersectWithCone` |
//! | [`Cone::global_surface_intersect_with`] | `SmCone::GlobalSurfaceIntersect` |
//! | `add_ellipse_intervals_trimmed_to_two_cones` | `sm_AddEllipseIntervalsTrimmedToTwoCones` |
//!
//! Deviations: output arrays are returned together and always requested; unused
//! edge/angle arguments of the analytic routines are omitted. Ignored statuses
//! propagate Unported; errors which would leave an uninitialised output propagate.
//! A default `SmPoint2d` is `SM_UNDEF_DOUBLE`, not uninitialised, so an ignored
//! `ConvertUVFromSTEPToNURBS` failure keeps the converter-written U and that V.
//! The general intersection is supplied as a callback (the common `Surface` dispatch
//! passes the base `SmSurface::GlobalSurfaceIntersect`); it receives every original
//! argument. The coincident-cylinder `IntersectSurfaceBoundaries` calls run
//! [`Surface::intersect_surface_boundaries`] on the caller's common surfaces when
//! dispatched through `Surface`, else on bare copies of the cones; an absent
//! tolerance there (UB-123, a native null dereference) is `InvalidInput`.
//! Bounding boxes are those of
//! bare geometry (no face owner), with upstream's zone-tolerance expansion.
//! A generator solve with no solution explicitly writes EXTERIOR upstream:
//! intersections skip that result while the public inversion API still errors.
//! Start-plane transform failures propagate here; upstream initializes EXTERIOR
//! before that transform and skips the point on failure. Parallel boundary-output
//! arrays are checked before deduplication rather than assuming equal lengths.
//! Parallel-cylinder lines span the overlap of both requested domains converted to
//! STEP, not the full cylinders' axial extents, and are tested against both face domains at their
//! middle, not their bottom end, which a trimmed face domain skips (WR-259).
//! Conversion errors propagate; the original tolerance branches are kept.
//! Not upstream: a plane's section of the cone, a circle or an ellipse, touches a side of
//! the plane's domain where it overlaps it by up to the contact tolerance
//! (`within_contact_tol`) and both surfaces are faces'
//! (`Plane::make_new_plane_ellipse_in_contact`, docs/booleans.md §6).
//! WR-510 (#1525): a plane parallel to a cylinder's axis is also tangent when it lies
//! within the zone tolerance of a bounded face's wall along a line (the larger of the
//! cone's and the plane's face tolerances, 0 without a face) and that line lies in the
//! face's sweep, else its crossings are tested; bare surfaces keep upstream's test. "Within"
//! is read as every contact site reads it (`within_contact_tol`): a plane exactly the zone
//! tolerance into the wall, or off a cone's generator, is within it.
//! Where that tangent line is off the face and an end of the face's sweep lies between it
//! and a crossing, the face touches the plane along that end: one tangent line there, not
//! the crossing a little further on (#20390), as an arc that starts on a line a hair inside
//! its circle touches it at its start (`Ellipse::intersect_with_line`). That touch is read
//! with the rim's tolerance, [`contact_tol_3d`], and taken only along an end the requested
//! domain holds whose line meets the plane's domain; else the crossing stays.
//! A plane holding a generator of a cone (a box's face against a cone lying on it) touches
//! it along that generator: one tangent line in closed form, as for the cylinder, instead of
//! a traced curve through the tangency, whose repeated points the check refuses. It holds
//! the generator within a face's zone tolerance; a bare plane that dips into the cone does
//! only while its two crossings lie within `tol` of the generator, the cylinder's own test.
//! WR-787 (#15429): parallel cylinders that both bound faces and overlap past touching by
//! up to [`contact_tol_3d`] (`within_contact_tol`) touch along one line; bare surfaces keep
//! two crossings. Not upstream: the walls of a cone and a cone or cylinder with parallel axes
//! that both bound faces are read by the same rule (`parallel_walls_in_contact`): where their
//! overlap over the faces' common heights is greatest at an end and within the contact
//! tolerance, they touch at the end circles' touching points instead of going to the general
//! intersection, which traced the thin lens between the end circles' crossings.
//! No input-driven recursion is introduced.

use super::p2::Lies;
use super::{Cone, ConeStepInversion};
use crate::curve::curve::{Curve, CurveKind};
use crate::curve::ellipse::{Ellipse, EllipseOptions};
use crate::curve::line::{BoundedLineOptions, CurveLocationType, Line};
use crate::error::surface::SurfaceFailure;
use crate::error::{ignored, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::geom_utility::p1::{
    circle_coplanar_circle_intersect_in_contact, line_closest_point, line_plane_intersect,
    parallelogram_cross_vectors, CircleCircle,
};
use crate::geom::geom_utility::p2::segment_segment_intersect;
use crate::geom::tol::{
    approx_tol3d, are_same_to_tol, contact_tol_3d, is_zero, within_contact_tol,
};
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{sqrt, Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{max2, min2, EFF_ZERO, EFF_ZERO_SQRT, PI, UNDEF_DOUBLE};
use crate::nurbs::b_spline_curve::p3::bounded_scale;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::{BoundingBoxRequest, LocationType};
use crate::surface::plane::p2::PlaneOwner;
use crate::surface::plane::Plane;
use crate::surface::sphere::Sphere;
use crate::surface::surf_of_extrusion::SurfOfExtrusion;
use crate::surface::surf_of_revolution::p3::Revolved;
use crate::surface::surf_of_revolution::SurfOfRevolution;
use crate::surface::surface::p2::{SurfaceIntersection, TsectCurveType, CONE_TYPE, CYLINDER_TYPE};
use crate::surface::surface::{Surface, SurfaceKind};

const OP: &str = "surface::cone::p3";

/// The explicitly typed other surface, retaining analytic virtual dispatch.
#[derive(Clone, Copy)]
pub enum IntersectTarget<'a> {
    /// Another cone or cylinder; cylinders have a different upstream type code.
    Cone(&'a Cone),
    /// A plane.
    Plane(&'a Plane),
    /// A general surface of revolution.
    Revolution(&'a SurfOfRevolution),
    /// A sphere.
    Sphere(&'a Sphere),
    /// A surface of extrusion.
    Extrusion(&'a SurfOfExtrusion),
    /// A surface already represented by the shared enum.
    Surface(&'a Surface),
}

/// Full inputs for the general intersector callback, including edge flags and
/// optional tolerances which the analytic routines do not use.
pub struct GeneralIntersectionRequest<'a> {
    /// Creation context and tolerances.
    pub kernel: &'a Kernel,
    /// This cone (retain its analytic overrides).
    pub cone: &'a Cone,
    /// This cone's requested NURB domain.
    pub domain: &'a Extent2d,
    /// The other surface.
    pub other: IntersectTarget<'a>,
    /// Its requested NURB domain.
    pub other_domain: &'a Extent2d,
    /// Surface boundary participation flags, in operand order.
    pub use_surface_edges: [bool; 2],
    /// Optional approximation tolerance, before context clamping.
    pub approx_tol_3d: Option<f64>,
    /// Optional angular tolerance in radians.
    pub ang_tol_rad: Option<f64>,
}

fn add(out: &mut SurfaceIntersection, curve: Curve, kind: TsectCurveType) {
    out.curves_3d.push(curve);
    out.surface1_uv_curves.push(None);
    out.surface2_uv_curves.push(None);
    out.curve_types.push(kind);
    out.deviations.push(0.0);
}

fn append(out: &mut SurfaceIntersection, more: SurfaceIntersection) {
    out.curves_3d.extend(more.curves_3d);
    out.surface1_uv_curves.extend(more.surface1_uv_curves);
    out.surface2_uv_curves.extend(more.surface2_uv_curves);
    out.curve_types.extend(more.curve_types);
    out.deviations.extend(more.deviations);
}

fn append_boundary_intersections(
    k: &Kernel,
    out: &mut SurfaceIntersection,
    mut second: SurfaceIntersection,
    tol: f64,
) -> Result<()> {
    for result in [&*out, &second] {
        let count = result.curves_3d.len();
        if result.surface1_uv_curves.len() != count
            || result.surface2_uv_curves.len() != count
            || result.curve_types.len() != count
            || result.deviations.len() != count
        {
            return Err(SolidError::surface(
                OP,
                SurfaceFailure::Defect {
                    why: "an intersection result's lists differ in length, though the \
                          intersections push one entry to each list per curve",
                },
            ));
        }
    }
    for (i, first) in out.curves_3d.iter().enumerate() {
        let mut duplicate = None;
        for (j, candidate) in second.curves_3d.iter().enumerate() {
            let coincidence = ignored(super::total_coincidence_checker(
                k,
                first,
                &first.natural_interval(),
                candidate,
                &candidate.natural_interval(),
                tol,
            ))?;
            if coincidence.is_some_and(|c| c.coincident) {
                duplicate = Some(j);
                break;
            }
        }
        if let Some(j) = duplicate {
            second.curves_3d.remove(j);
            second.surface1_uv_curves.remove(j);
            second.surface2_uv_curves.remove(j);
            second.curve_types.remove(j);
            second.deviations.remove(j);
            if let Some(kind) = out.curve_types.get_mut(i) {
                *kind = TsectCurveType::Coincident;
            }
        }
    }
    // The upstream second boundary call appends UV arrays without
    // reversing them; keep that order even though operands swapped.
    append(out, second);
    Ok(())
}

/// `IntersectSurfaceBoundaries` of `this` against `other` (both wrapping cones), as
/// the coincident-cylinder branch requests it: every output array, the boundary
/// curves with no UV curves and type `SM_TC_TANGENT`.
fn boundary_intersections(
    k: &Kernel,
    this: &Surface,
    domain: &Extent2d,
    other: &Surface,
    other_domain: &Extent2d,
    approx_tol: Option<f64>,
) -> Result<SurfaceIntersection> {
    // Upstream passes `*pdOptApproxTol3d` here, dereferencing an absent tolerance
    // (UB-123); the FFI refuses that input.
    let Some(tol) = approx_tol else {
        return Err(SolidError::invalid_input(
            OP,
            "coincident cylinders without an approximation tolerance (UB-123)",
        ));
    };
    let found = this.intersect_surface_boundaries(k, domain, other, other_domain, tol)?;
    let count = found.curves_3d.len();
    Ok(SurfaceIntersection {
        curves_3d: found.curves_3d,
        surface1_uv_curves: vec![None; count],
        surface2_uv_curves: vec![None; count],
        curve_types: vec![TsectCurveType::Tangent; count],
        deviations: found.deviations,
    })
}

fn bbox(k: &Kernel, cone: &Cone, domain: &Extent2d) -> Result<Extent3d> {
    cone.rev()
        .base()
        .calculate_bounding_box(
            k,
            domain,
            &BoundingBoxRequest {
                normal: true,
                expand_by_zone_tol: true,
                ..BoundingBoxRequest::default()
            },
        )?
        .normal
        .ok_or_else(|| {
            SolidError::surface(
                OP,
                SurfaceFailure::Defect {
                    why: "the B-spline bounding box routine, asked for the normal box, \
                          returned without it, though it returns every box it is asked for",
                },
            )
        })
}

fn angle_in_sweep(cone: &Cone, axis: Vec3, direction: Vec3, tol: f64) -> Result<bool> {
    let angle = axis.ccw_angle_between(cone.rev().position().x_axis(), direction)?;
    let sweep = cone.rev().step_uv_domain().u_interval();
    // Snap and compare against the raw start/end angles (`dStartAng`/`dEndAng`), as
    // upstream does; only the periodic mapping uses the normalised sweep
    // (`sSweepIvl`), so a reversed angle range matches the C++ (no curve).
    let start = cone.rev().start_angle_deg();
    let end = cone.rev().end_angle_deg();
    let mut deg = sweep
        .contains_periodic_value(angle * 180.0 / PI, 360.0, 0.0)
        .periodic_value;
    // A full turn contains every direction. Tolerant periodic containment can
    // retain an angle just outside the interval; the exact comparison below
    // must use its equivalent representative inside that full turn.
    if end - start >= 360.0 && (deg < start || deg > end) {
        deg = Extent1d::from_min_max(start, start + 360.0).periodic_wrap(deg);
    }
    if are_same_to_tol(deg, start, tol) {
        deg = start;
    } else if are_same_to_tol(deg, end, tol) {
        deg = end;
    }
    Ok(deg >= start && deg <= end)
}

/// The direction, from the axis, of the end of the cone's sweep that lies strictly between
/// `tangent` (the direction of the plane's tangent line, off the sweep) and `crossing` (the
/// direction of a crossing line in the sweep), the short way round, and that the requested
/// `domain` holds: the generator along which a face that starts on the lens of a plane a
/// hair inside its wall touches that plane. `None` when neither end does (an end of the
/// surface's sweep that the requested domain stops short of is not an end of the face).
fn sweep_end_on_the_lens(
    k: &Kernel,
    cone: &Cone,
    domain: &Extent2d,
    axis: Vec3,
    tangent: Vec3,
    crossing: Vec3,
) -> Result<Option<Vec3>> {
    let x_axis = cone.rev().position().x_axis();
    let from_x = |direction: Vec3| axis.ccw_angle_between(x_axis, direction);
    // the angle from the tangent line, in (-pi, pi]
    let turn = |angle: f64, tangent_angle: f64| {
        let mut d = (angle - tangent_angle) % (2.0 * PI);
        if d > PI {
            d -= 2.0 * PI;
        } else if d <= -PI {
            d += 2.0 * PI;
        }
        d
    };
    let tangent_angle = from_x(tangent)?;
    let to_crossing = turn(from_x(crossing)?, tangent_angle);
    let step = cone.rev().step_uv_domain();
    for end_deg in [cone.rev().start_angle_deg(), cone.rev().end_angle_deg()] {
        let end = end_deg * PI / 180.0;
        let to_end = turn(end, tangent_angle);
        if to_end * to_crossing > 0.0 && to_end.abs() < to_crossing.abs() {
            // the end as the requested domain sees it: the coordinate of its generator
            // that does not change along the axis
            let low = cone.convert_uv_from_step_to_nurbs(k, Point2::new(end_deg, step.v_min()))?;
            let high = cone.convert_uv_from_step_to_nurbs(k, Point2::new(end_deg, step.v_max()))?;
            let (at, held) = if (low.x - high.x).abs() <= (low.y - high.y).abs() {
                (low.x, domain.u_interval())
            } else {
                (low.y, domain.v_interval())
            };
            if !held.contains_value(at, crate::geom::tol::ScaledZero::scaled_zero(&held)) {
                continue;
            }
            let y_axis = axis.cross(x_axis);
            return Ok(Some(det::cos(end) * x_axis + det::sin(end) * y_axis));
        }
    }
    Ok(None)
}

/// Not upstream (#20390 follow-up): the section of a cone by a plane along its axis that
/// touches the cone's nearer rim circle exactly or comes within its contact tolerance from
/// the inside (`d`, the plane's distance from the axis, equal to or a hair under the rim radius). The rim
/// then touches the plane at one point, the foot of the axis on the plane at that rim
/// (an arc that starts on a line a hair inside its circle touches it there,
/// `Ellipse::intersect_with_line`, docs/booleans.md §6), and a cylinder that ends on the
/// same rim reads the plane as tangent along the generator through it (WR-510); the
/// general intersector's two pieces instead end where the rim crosses the plane,
/// `sqrt(r^2 - d^2)` either side of that point, so an edge of the plane's face that ends
/// at the touch meets the cone at a vertex the rim and the wall do not have. This is the
/// section as one hyperbola through the touch, its branch on the plane over the cone's
/// whole height and sweep, `x = d / tan(a) cosh u` along the axis and `y = d sinh u` square
/// to it, centred on the apex, within the rim's contact tolerance of the cone below the rim
/// and on the cone above it. Where the touch lies on a side of the plane's domain (a line
/// edge of the plane's face through it, `touch_on_a_side`, #36333), the exact section's
/// vertex, `lens / sin(a)` below the rim, crosses the rim's plane, and so the rim and that
/// line edge, at the lens's two ends: within the tolerance of both edges all across the
/// lens, it met each edge where the rounding put the solve (at the touch, at a crossing or
/// past it, one point per edge, 2e-5 apart for a prism's flat 2.4e-10 inside a cone ring's
/// rim of radius 8), and the merge related an edge to a vertex that is not its end. There
/// the section is taken instead of the cone narrowed by `lens` at the near rim and not at the
/// far one: on the plane exactly, inside the cone's wall by `lens` at the touch, its vertex,
/// and by less up to the far rim, where it ends on the rim itself, the point an edge of the
/// plane's face meets that rim at. (The cone moved along its axis, `lens` inside all along,
/// ended up to `lens r / sqrt(r^2 - d^2)` along the far rim's plane from that point: a corner
/// the contact tolerance outside the far rim had its two flats' sections and the rim at
/// vertices a tolerance and a half apart.) Its branch is trimmed to the plane's domain
/// whole, and a piece that runs through the touch is split there, so each edge meets it at
/// a piece's end, the one point every site reads; a domain the branch only grazes there
/// from outside has the one point, a touch (#33610). Elsewhere (a face that runs on past
/// the rim) the branch stays one piece: a vertex at an exact tangency with a curve of the
/// face is one the face narrows to (12060's tangent-wall chamfers). `None` keeps the
/// general intersector: no lens within that tolerance, the apex inside the height, or the
/// touch off the sweep.
///
/// A plane that stands a hair outside the rim (`lens < 0`, #37653) cuts the cone in the same
/// branch, whole, and exactly: its vertex is on the wall, `-lens / |slope|` above the rim, so
/// no tolerance is spent on it. It is given here where the rim or the rim's plane is within
/// the intersection tolerance of the branch: there the general intersector took the rim and
/// the side of the plane's patch along it for one contact, and drew the fitted curve through
/// the point midway between the two. At slope 1 and 4.25e-6 outside it left the section by
/// 4.8e-6 there, over 5e-4 to either side, and met that side 1.4e-4 beside the place the rim
/// did. The boolean then had one place where another face had two, and was refused. Farther
/// out the general intersector meets no such pair, and keeps the section.
///
/// # Errors
///
/// Those of the angles and the plane's trim.
#[allow(clippy::too_many_arguments)]
fn section_touching_a_rim(
    k: &Kernel,
    cone: &Cone,
    plane: &Plane,
    other_domain: &Extent2d,
    normal: Vec3,
    distance: f64,
    tol: f64,
    ang_tol: f64,
) -> Result<Option<SurfaceIntersection>> {
    let position = cone.rev().position();
    let axis = position.z_axis();
    let origin = position.origin();
    let slope = cone.tan_semi_angle();
    if !slope.is_finite() || slope.abs() <= EFF_ZERO {
        return Ok(None);
    }
    let step = cone.rev().step_uv_domain();
    let apex_h = -cone.base_radius() / slope;
    if !apex_h.is_finite() || (apex_h >= step.v_min() && apex_h <= step.v_max()) {
        return Ok(None);
    }
    let (rb, rt) = (
        cone.radius(step.v_min()).abs(),
        cone.radius(step.v_max()).abs(),
    );
    let (near, near_h, far) = if rb <= rt {
        (rb, step.v_min(), rt)
    } else {
        (rt, step.v_max(), rb)
    };
    let d = distance.abs();
    let rim = origin + near_h * axis;
    // (the rim's contact with the plane as every contact site reads it, `within_contact_tol`,
    // with the rim's tolerance, `contact_tol_3d`)
    let size = rim
        .max_dimension()
        .max(plane.position().origin().max_dimension())
        + near;
    let lens = near - d;
    // The hyperbola's vertex lies on the generator through the touch, below the rim by
    // `lens` across the axis and `lens / |slope|` along it: `lens / sin(a)` from the touch,
    // the farthest any of its points between the rim's two crossings lies from the face
    // (#24264: a wall of slope 1e-3 a hair inside its rim put the vertex 1e-3 below it,
    // and 1e-5 inside a wall of slope 1 put it 1.4e-5 off). Only a vertex within the
    // contact tolerance of the touch is the touch.
    let off = lens * det::hypot(1.0, slope) / slope.abs();
    // The frame evaluations and the distance read-back each take at most 16 rounded
    // steps, on coordinates bounded by `size` and radius `far` (the same gamma(32)
    // bound used for the section's deviation below). A gap inside that bound is not
    // evidence of a near miss: keep the original touch branch, statement for statement.
    let gap = -lens;
    let near = gap > crate::nurbs::math::gamma(32) * (size + far)
        && far > d
        && !within_contact_tol(far - d, contact_tol_3d(k), size)
        && within_contact_tol(min2(gap, gap / slope.abs()), 2.0 * contact_tol_3d(k), size);
    let clears = near && k.near_touches.resolve();
    if !clears
        && !(lens >= 0.0
            && far > d
            && off.is_finite()
            && within_contact_tol(off, contact_tol_3d(k), size))
    {
        return Ok(None);
    }
    // the touch, from the axis
    let dir = if distance > 0.0 { -normal } else { normal };
    let start = cone.rev().start_angle_deg();
    let end = cone.rev().end_angle_deg();
    let mut u_range = Extent1d::from_min_max(-det::acosh(far / d), det::acosh(far / d));
    if end - start < 360.0 - ang_tol {
        if !angle_in_sweep(cone, axis, dir, ang_tol)? {
            return Ok(None);
        }
        // The point at `u` lies `atan(t sinh u)` round the axis from the touch
        // (counterclockwise), with `t` the side `axis x dir` takes of `axis x normal`;
        // the sweep holds the touch, so its part within a quarter turn either side is one
        // interval round it.
        let touch_deg = axis.ccw_angle_between(position.x_axis(), dir)? * 180.0 / PI;
        let mut rel = (touch_deg - start) % 360.0;
        if rel < 0.0 {
            rel += 360.0;
        }
        if clears {
            // Only the near-miss construction excludes a second piece past the sweep's gap.
            let reach = det::acos(d / far) * 180.0 / PI;
            if 360.0 - rel < reach || 360.0 - (end - start - rel) < reach {
                return Ok(None);
            }
        }
        let before = (-rel).max(-90.0);
        let after = (end - start - rel).min(90.0);
        let side = if distance > 0.0 { -1.0 } else { 1.0 };
        let at = |deg: f64| -> f64 {
            if deg.abs() >= 90.0 {
                side * deg.signum() * f64::INFINITY
            } else {
                side * det::asinh(det::tan(deg * PI / 180.0))
            }
        };
        let sweep = Extent1d::from_min_max(at(before), at(after));
        let lo = u_range.min().max(sweep.min());
        let hi = u_range.max().min(sweep.max());
        if lo >= hi || lo.is_nan() || hi.is_nan() {
            return Ok(None);
        }
        u_range = Extent1d::from_min_max(lo, hi);
    }
    let sigma = if (step.v_min() + step.v_max()) / 2.0 > apex_h {
        1.0
    } else {
        -1.0
    };
    let (a, b) = (d / slope.abs(), d);
    // the touch: the foot of the axis on the plane at the rim
    let touch = rim - distance * normal;
    let on_a_side = !clears && touch_on_a_side(plane, other_domain, touch, contact_tol_3d(k), size);
    // (the narrowed cone's `a`: its radius grows from `d` at the near rim to the far rim's)
    let a = if on_a_side {
        d * (step.v_max() - step.v_min()).abs() / (far - d)
    } else {
        a
    };
    // The cone narrowed at the near rim to the plane's distance is `lens` narrower there and
    // less above, so no point of its section lies farther than that from this cone, but for
    // rounding: a point is some 16 rounded steps from the cone's and the plane's frames, and
    // what reads its distance back takes as many again, on numbers up to the coordinates'
    // size and the far rim's radius (docs/ssi.md, invariant 4: a curve lies within the
    // deviation it is reported with). The exact section lies on both.
    let deviation = if on_a_side {
        lens + crate::nurbs::math::gamma(32) * (size + far)
    } else {
        0.0
    };
    let pieces = if on_a_side {
        // A line edge of the plane's face runs through the touch (#36333): the section
        // of the cone narrowed there, whose vertex is the touch, the centre `a` from it.
        let center = touch - sigma * a * axis;
        let y_axis = axis.cross(normal).unitize_or_z();
        let branch = |range: Extent1d| {
            Curve::from(crate::curve::hyperbola::Hyperbola::new(
                center,
                sigma * axis,
                y_axis,
                range,
                a,
                b,
                3,
            ))
        };
        // The whole branch is trimmed first: where it grazes the side from outside (the
        // plane's patch beyond the rim), the touch is the trim's one point piece (#33610),
        // which each half trimmed on its own would give again. A point where the branch
        // stays in the domain on both sides is no crossing: the side runs along it there.
        let whole =
            plane.trim_curve_to_plane_domain_joined(k, other_domain, &branch(u_range), tol)?;
        // Then a piece through the touch is split there, and an end that another side of the
        // domain gives a piece within the contact tolerance of the touch (the face's corner
        // there) is the touch, not the trim's own solution for it: every site reads the one
        // point. Where the sweep or the far rim ends the branch itself within that tolerance
        // (a wall swept from 1e-9 degrees short of the touch leaves 7e-11, too short a piece
        // to hold a NURBS form), its pieces stay as trimmed: that end is the touch, by the
        // same tolerance.
        // (`far_from_touch`: the branch's point at `u` against its vertex)
        let far_from_touch = |u: f64| {
            let reach = det::hypot(a * (det::cosh(u) - 1.0), b * det::sinh(u));
            !within_contact_tol(reach, contact_tol_3d(k), size)
        };
        let splits = far_from_touch(u_range.min()) && far_from_touch(u_range.max());
        let mut pieces = Vec::new();
        for piece in whole {
            let over = piece.natural_interval();
            if !splits || piece.is_degenerate(k, EFF_ZERO, None)? {
                pieces.push(piece);
                continue;
            }
            // (`u` at the piece's ends, read off the points: a trimmed branch's interval is
            // its NURBS form's, which is `u` at the ends of the branch only)
            let u_at = |t: f64| -> Result<f64> {
                let across = (piece.evaluate_point(k, t)? - center).dot(y_axis);
                let u = det::asinh(across / b);
                Ok(if far_from_touch(u) { u } else { 0.0 })
            };
            let (lo, hi) = (u_at(over.min())?, u_at(over.max())?);
            if lo < 0.0 && hi > 0.0 {
                pieces.push(branch(Extent1d::from_min_max(lo, 0.0)));
                pieces.push(branch(Extent1d::from_min_max(0.0, hi)));
            } else if lo < hi && (is_zero(lo) || is_zero(hi)) {
                pieces.push(branch(Extent1d::from_min_max(lo, hi)));
            } else {
                pieces.push(piece);
            }
        }
        pieces
    } else if clears {
        let center = origin + apex_h * axis - distance * normal;
        let across = axis.cross(normal).unitize_or_z();
        let branch = |range: Extent1d| {
            Curve::from(crate::curve::hyperbola::Hyperbola::new(
                center,
                sigma * axis,
                across,
                range,
                a,
                b,
                3,
            ))
        };
        let trimmed =
            plane.trim_curve_to_plane_domain_joined(k, other_domain, &branch(u_range), tol)?;
        rejoined(
            k,
            trimmed,
            |p| det::asinh((p - center).dot(across) / b),
            branch,
        )?
    } else {
        let apex = origin + apex_h * axis;
        let curve = Curve::from(crate::curve::hyperbola::Hyperbola::new(
            apex - distance * normal,
            sigma * axis,
            axis.cross(normal).unitize_or_z(),
            u_range,
            a,
            b,
            3,
        ));
        plane.trim_curve_to_plane_domain(k, other_domain, &curve, tol)?
    };
    // Not upstream (#33610): a point piece (the trim's touch, where the hyperbola grazes a
    // side of the plane's domain from outside) is a touch, typed as the sphere's, the
    // surface of revolution's and the extrusion's plane sections type theirs. Its interval
    // is the point curve's own, not the hyperbola's, so the vertex check does not read it.
    let mut kinds = Vec::new();
    for piece in &pieces {
        kinds.push(if piece.is_degenerate(k, EFF_ZERO, None)? {
            TsectCurveType::Touching
        } else if resolves_its_vertex(piece.natural_interval(), u_range, a, b) {
            TsectCurveType::Crossing
        } else {
            return Ok(None);
        });
    }
    let mut out = SurfaceIntersection::default();
    for (piece, kind) in pieces.into_iter().zip(kinds) {
        add(&mut out, piece, kind);
        if let Some(d) = out.deviations.last_mut() {
            *d = deviation;
        }
    }
    Ok(Some(out))
}

/// Not upstream (#36333): whether `touch` lies within the contact tolerance `contact`
/// (`within_contact_tol`, at `size`) of a side of the plane's `domain`, its four sides read
/// as [`Plane::make_new_plane_ellipse_in_contact`] reads them: where a face's domain, the
/// box of its trims, has a side along the face's own boundary, a line edge of the face
/// through the touch of a rim the plane comes within that tolerance of.
fn touch_on_a_side(
    plane: &Plane,
    domain: &Extent2d,
    touch: Point3,
    contact: f64,
    size: f64,
) -> bool {
    let (lo, hi) = (domain.min(), domain.max());
    let corners = [
        Point2::new(lo.x, lo.y),
        Point2::new(hi.x, lo.y),
        Point2::new(hi.x, hi.y),
        Point2::new(lo.x, hi.y),
    ]
    .map(|uv| plane.evaluate_point_fast(uv));
    let next = corners.iter().cycle().skip(1);
    corners.iter().zip(next).any(|(&from, &to)| {
        let along = line_closest_point(from, to - from, touch).clamp(0.0, 1.0);
        let gap = (touch - (from + along * (to - from))).length();
        gap.is_finite() && within_contact_tol(gap, contact, size)
    })
}

/// Not upstream (#37653): the pieces of one curve a trim gave, in its order, with each run of
/// pieces that share an end made one again. `parameter` is the curve's parameter at a point
/// of it and `over` the curve over an interval of that parameter. A point piece (a touch)
/// stays as it is.
///
/// # Errors
///
/// Those of the evaluations at the pieces' ends.
fn rejoined(
    k: &Kernel,
    pieces: Vec<Curve>,
    parameter: impl Fn(Point3) -> f64,
    over: impl Fn(Extent1d) -> Curve,
) -> Result<Vec<Curve>> {
    let mut out: Vec<Curve> = Vec::new();
    // the last piece in `out`, where it is no point: its start's parameter and its end
    let mut last: Option<(f64, Point3)> = None;
    for piece in pieces {
        if piece.is_degenerate(k, EFF_ZERO, None)? {
            out.push(piece);
            last = None;
            continue;
        }
        let ivl = piece.natural_interval();
        let start = piece.evaluate_point(k, ivl.min())?;
        let end = piece.evaluate_point(k, ivl.max())?;
        // (two evaluations of the trim's one parameter there)
        let shared =
            last.filter(|(_, p)| p.distance(start) <= EFF_ZERO * (1.0 + p.max_dimension()));
        let (from, piece) = match shared {
            Some((from, _)) => {
                out.pop();
                (from, over(Extent1d::from_min_max(from, parameter(end))))
            }
            None => (parameter(start), piece),
        };
        out.push(piece);
        last = Some((from, end));
    }
    Ok(out)
}

/// Not upstream (#24264): whether the piece over `piece` (within `u_range`) of the
/// hyperbola `(a cosh u, b sinh u)` clears the sharp-end splitting threshold. Its
/// smallest radius of curvature, `(a^2 sinh^2 u +
/// b^2 cosh^2 u)^(3/2) / (a b)` at the `u` nearest the vertex, above a ten-thousandth of
/// its average speed, the diagonal of its box over the length of `piece`
/// ([`bounded_scale`], read as [`BSplineCurve::split_sharp_ends`] reads it). The radius at
/// the vertex is `b^2 / a`, `d tan(a)` of the cone, while the speed grows to `a sinh u`
/// along the axis: a slender wall (slope 1e-3, radius 0.004) cut over its height reads as
/// a kink, which the general intersector's pieces do not.
fn resolves_its_vertex(piece: Extent1d, u_range: Extent1d, a: f64, b: f64) -> bool {
    let (u0, u1) = (piece.min(), piece.max());
    let slack = EFF_ZERO * (1.0 + u_range.min().abs().max(u_range.max().abs()));
    if !(u0 < u1 && u0 >= u_range.min() - slack && u1 <= u_range.max() + slack) {
        return false;
    }
    let nearest = u0.max(0.0).min(u1);
    let farthest = u0.abs().max(u1.abs());
    let along = a * (det::cosh(farthest) - det::cosh(nearest));
    let across = b * (det::sinh(u1) - det::sinh(u0));
    let (tol, _) = bounded_scale(det::hypot(along, across), u1 - u0);
    let (sh, ch) = (det::sinh(nearest), det::cosh(nearest));
    let speed_sq = a * a * sh * sh + b * b * ch * ch;
    let radius = speed_sq * sqrt(speed_sq) / (a * b);
    radius.is_finite() && tol.is_finite() && radius > tol
}

/// What [`HeldGenerator::tangent_line`] reads a plane and a cone's wall from.
struct HeldGenerator<'a> {
    plane: &'a Plane,
    other_domain: &'a Extent2d,
    axis: Vec3,
    normal: Vec3,
    bottom: Point3,
    top: Point3,
    zone_tol: f64,
    tol: f64,
    ang_tol: f64,
}

impl HeldGenerator<'_> {
    /// The tangent line along which the plane holds a whole generator of `cone`, trimmed to
    /// the plane's domain, or `None`.
    ///
    /// A plane that holds a whole generator of the cone touches it along that generator: a
    /// tangent line, in closed form as the parallel cylinder's. Only the generator under the
    /// normal can lie in the plane: a plane holding a generator and the circle's tangent where
    /// it meets the rim is the tangent plane there, whose normal leans from the axis toward
    /// that generator.
    ///
    /// The plane holds the generator when both of its ends are on the plane; the plane's
    /// distance is affine along the generator, so it is then on the plane between them too.
    /// Within a face's zone tolerance that is a contact, as for the cylinder (WR-510). A bare
    /// surface keeps the cylinder's upstream test. The plane may stand off the cone by up to
    /// `tol`. Where it dips in by `e`, it does so by `e / c` within a cross-section, `c` being
    /// the cosine of the plane's tilt from the axis. There it cuts a rim of radius at most `r`
    /// in a chord whose ends lie `sqrt(2 r e / c)` from the generator. The two crossings are
    /// one line only when that is within `tol`.
    fn tangent_line(&self, cone: &Cone) -> Result<Option<SurfaceIntersection>> {
        let Self {
            plane,
            other_domain,
            axis,
            normal,
            bottom,
            top,
            zone_tol,
            tol,
            ang_tol,
        } = *self;
        let plane_origin = plane.position().origin();
        let lean = normal - normal.dot(axis) * axis;
        let tilt = lean.length();
        if tilt <= EFF_ZERO {
            return Ok(None);
        }
        let lean = lean.unitize_or_z();
        let (bot_radius, top_radius) = (cone.bot_radius(), cone.top_radius());
        let reach = bot_radius.max(top_radius);
        for d in [lean, -lean] {
            let start = bottom + bot_radius * d;
            let end = top + top_radius * d;
            // How far `p` lies past the plane, away from the axis: above 0 where the
            // plane cuts into the cone at that end.
            let side = d.dot(normal).signum();
            let size = plane_origin
                .max_dimension()
                .max(bottom.max_dimension().max(top.max_dimension()) + reach);
            let held = |p: Point3| {
                let e = (p - plane_origin).dot(normal) * side;
                (zone_tol > 0.0 && within_contact_tol(e.abs(), zone_tol, size))
                    || (e <= 0.0 && -e <= tol)
                    || (e > 0.0 && 2.0 * reach * e / tilt <= tol * tol)
            };
            if held(start) && held(end) && angle_in_sweep(cone, axis, d, ang_tol)? {
                let mut out = SurfaceIntersection::default();
                add_plane_line(
                    &mut out,
                    plane,
                    other_domain,
                    start,
                    end,
                    tol,
                    TsectCurveType::Tangent,
                )?;
                return Ok(Some(out));
            }
        }
        Ok(None)
    }
}

fn add_plane_line(
    out: &mut SurfaceIntersection,
    plane: &Plane,
    domain: &Extent2d,
    start: Point3,
    end: Point3,
    tol: f64,
    kind: TsectCurveType,
) -> Result<()> {
    let (curve, found_interval) = plane.make_new_plane_line(domain, start, end, tol)?;
    if let Some(curve) = curve {
        add(
            out,
            curve,
            if found_interval {
                kind
            } else {
                TsectCurveType::Touching
            },
        );
    }
    Ok(())
}

fn add_plane_ellipses(k: &Kernel, out: &mut SurfaceIntersection, curves: Vec<Curve>) -> Result<()> {
    for curve in curves {
        let kind = if curve.is_degenerate(k, EFF_ZERO, None)? {
            TsectCurveType::Touching
        } else {
            TsectCurveType::Crossing
        };
        add(out, curve, kind);
    }
    Ok(())
}

/// `sm_GetEllipseTrimIntervals` ([`super::p2::ellipse_trim_intervals`]) with the
/// ellipse's angular interval, and how the ellipse lies to the wall.
fn ellipse_trim_intervals(
    k: &Kernel,
    center: Point3,
    x: Vec3,
    y: Vec3,
    rx: f64,
    ry: f64,
    angles: Extent1d,
    cone: &Cone,
    domain: &Extent2d,
    tol: f64,
    lies: Lies,
) -> Result<Vec<Extent1d>> {
    super::p2::ellipse_trim_intervals_on(
        k,
        center,
        x,
        y,
        rx,
        ry,
        angles.min(),
        angles.max(),
        cone,
        domain,
        tol,
        lies,
    )
}

impl Cone {
    /// Analytic intersection with a plane, returning `(needs_general, curves)`.
    /// Hyperbolic/parabolic sections and an off-axis parallel cut of a true cone
    /// request the general intersector. Domains are NURB domains, not STEP domains.
    ///
    /// # Errors
    /// Geometry/conversion failures, or an unfinished ellipse-trimming dependency.
    pub fn intersect_with_plane(
        &self,
        k: &Kernel,
        domain: &Extent2d,
        plane: &Plane,
        other_domain: &Extent2d,
        approx_tol: Option<f64>,
    ) -> Result<(bool, SurfaceIntersection)> {
        self.intersect_with_plane_owned(
            k,
            domain,
            plane,
            PlaneOwner::NoFace,
            other_domain,
            approx_tol,
            [None, None],
        )
    }

    /// [`Cone::intersect_with_plane`] with the plane's owner: its box is expanded by the
    /// tolerance of the plane's face (`GetFace()->GetTolerance()`), else by
    /// `SM_ZONE_TOL_3D`. `zone_tols` are the zone tolerances of the cone's face and of
    /// the plane's face (`None`: no face, 0), read only by the WR-510 tangency test.
    ///
    /// # Errors
    ///
    /// Those of [`Cone::intersect_with_plane`]; [`SolidError::Unported`]
    /// (`SmFace::GetTolerance`) for a plane with a face whose tolerance is not cached.
    pub(crate) fn intersect_with_plane_owned(
        &self,
        k: &Kernel,
        domain: &Extent2d,
        plane: &Plane,
        plane_owner: PlaneOwner,
        other_domain: &Extent2d,
        approx_tol: Option<f64>,
        zone_tols: [Option<f64>; 2],
    ) -> Result<(bool, SurfaceIntersection)> {
        let mut out = SurfaceIntersection::default();
        let tol = approx_tol.map_or(EFF_ZERO_SQRT, |t| approx_tol3d(k, t));
        // a section a hair past a side of the plane's domain touches it where both
        // surfaces are faces' (`Plane::make_new_plane_ellipse_in_contact`); bare surfaces keep
        // upstream's
        let contact = if zone_tols.iter().all(Option::is_some) {
            contact_tol_3d(k)
        } else {
            0.0
        };
        let box1 = bbox(k, self, domain)?;
        // crPlane.CalculateBoundingBox: expanded by its face's tolerance (no face:
        // SM_ZONE_TOL_3D)
        let mut box2 = plane.bounding_boxes(k, other_domain, plane_owner)?.0;
        box2.expand_absolute(tol);
        if box1.are_disjoint(&box2, 0.0) {
            return Ok((false, out));
        }
        let height = self.height(k)?;
        let position = self.rev().position();
        let axis = position.z_axis();
        let step = self.rev().step_uv_domain();
        let bottom = position.origin() + step.v_min() * axis;
        let top = position.origin() + step.v_max() * axis;
        let mut normal = plane.position().z_axis();
        let plane_origin = plane.position().origin();
        let ang_tol = EFF_ZERO * 100.0 * 360.0;
        let mut angle = axis.angle_between(normal)?;
        if angle > PI / 2.0 {
            angle = PI - angle;
            normal = -normal;
        }
        let distance = (bottom - plane_origin).dot(normal);
        let bot_radius = self.bot_radius();
        if PI / 2.0 - angle < ang_tol {
            let ext = self.step_linear_param_extent().0;
            let line_max = ext.length();
            let vec = axis.cross(normal);
            if self.is_cylinder() {
                let scale = height / ext.length();
                if distance.abs() > bot_radius + tol {
                    return Ok((false, out));
                }
                // Upstream: tangent, or the two crossing lines are within tolerance of each
                // other. WR-510 (#1525; tangency-labs/smlib#55, merged as bd20f6e): also
                // tangent within the zone tolerance of a face either surface bounds, so a
                // plane a hair off a face's wall is one line; bare surfaces (zone tolerance
                // 0) keep their two lines. Only when that line lies in the face's sweep: a
                // sweep ending between it and a crossing keeps the crossing.
                let zone_tol = zone_tols[0].unwrap_or(0.0).max(zone_tols[1].unwrap_or(0.0));
                let dir = if distance > 0.0 { -normal } else { normal };
                let line_in_sweep = angle_in_sweep(self, axis, dir, ang_tol)?;
                // (within the zone tolerance as every contact site reads it,
                // `within_contact_tol`)
                let size = bottom.max_dimension().max(plane_origin.max_dimension()) + bot_radius;
                let tangent = distance.abs() >= bot_radius
                    || (distance.abs() > bot_radius - tol
                        && bot_radius * bot_radius - distance * distance < tol * tol)
                    || (zone_tol > 0.0
                        && within_contact_tol(bot_radius - distance.abs(), zone_tol, size)
                        && line_in_sweep);
                // The touch at an end of the sweep (below) is the contact the face's rim
                // reads against the plane's edge, so it takes the rim's tolerance,
                // `contact_tol_3d`, not the faces' zone tolerance, which may have grown
                // past it: between the two the rim crosses, and so does the wall. As at the
                // rim, a wall whose whole circle lies within that tolerance of the plane
                // touches it at no single line and keeps its crossings
                // (`line_coplanar_circle_intersect_distinct`).
                let end_contact = zone_tol > 0.0
                    && within_contact_tol(bot_radius - distance.abs(), contact_tol_3d(k), size)
                    && !within_contact_tol(bot_radius + distance.abs(), contact_tol_3d(k), size);
                if tangent {
                    if line_in_sweep {
                        let start = bottom + bot_radius * dir;
                        let end = start + line_max * scale * axis;
                        add_plane_line(
                            &mut out,
                            plane,
                            other_domain,
                            start,
                            end,
                            tol,
                            TsectCurveType::Tangent,
                        )?;
                    }
                } else {
                    let center = bottom - distance * normal;
                    let val = sqrt(bot_radius * bot_radius - distance * distance);
                    for start in [center + val * vec, center - val * vec] {
                        if angle_in_sweep(self, axis, start - bottom, ang_tol)? {
                            // Not upstream (#20390): a plane in contact with the wall whose
                            // tangent line is off the face stays within the contact
                            // tolerance of the wall from that line to this crossing. An end
                            // of the face's sweep between the two lies on the plane by that
                            // tolerance, so the face touches the plane along it: one tangent
                            // line there, and no crossing a hair further on, as an arc that
                            // starts on a line a hair inside its circle touches it at its
                            // start (`Ellipse::intersect_with_line`, docs/booleans.md §6).
                            // Only with the tangent line off the face (a wall nearly all
                            // the way round holds it, and its start is then no end beside
                            // this crossing), only an end the requested domain holds, and
                            // only where the tangent line meets the plane's own domain: else
                            // the crossing stays, as the one curve of this pair there.
                            let touch = if end_contact && !line_in_sweep {
                                sweep_end_on_the_lens(k, self, domain, axis, dir, start - bottom)?
                            } else {
                                None
                            };
                            let mut touched = false;
                            if let Some(end_dir) = touch {
                                let from = bottom + bot_radius * end_dir;
                                let to = from + line_max * scale * axis;
                                if let (Some(curve), true) =
                                    plane.make_new_plane_line(other_domain, from, to, tol)?
                                {
                                    add(&mut out, curve, TsectCurveType::Tangent);
                                    touched = true;
                                }
                            }
                            if !touched {
                                let end = start + line_max * scale * axis;
                                add_plane_line(
                                    &mut out,
                                    plane,
                                    other_domain,
                                    start,
                                    end,
                                    tol,
                                    TsectCurveType::Crossing,
                                )?;
                            }
                        }
                    }
                }
            } else {
                if distance.abs() > EFF_ZERO {
                    let zone_tol = zone_tols[0].unwrap_or(0.0).max(zone_tols[1].unwrap_or(0.0));
                    // (bare surfaces keep the general intersector's pieces, as the
                    // cylinder's tangent reading above takes faces only)
                    if zone_tol > 0.0 {
                        if let Some(found) = section_touching_a_rim(
                            k,
                            self,
                            plane,
                            other_domain,
                            normal,
                            distance,
                            tol,
                            ang_tol,
                        )? {
                            return Ok((false, found));
                        }
                    }
                    return Ok((true, out));
                }
                for direction in [-vec, vec] {
                    if angle_in_sweep(self, axis, direction, ang_tol)? {
                        let start = bottom + bot_radius * direction;
                        let end = top + self.top_radius() * direction;
                        add_plane_line(
                            &mut out,
                            plane,
                            other_domain,
                            start,
                            end,
                            tol,
                            TsectCurveType::Crossing,
                        )?;
                    }
                }
            }
        } else if angle < ang_tol {
            let Some(mut v) = ignored(line_plane_intersect(
                position.origin(),
                axis,
                plane_origin,
                normal,
            ))?
            else {
                return Ok((true, out));
            };
            let v_domain = step.v_interval();
            if !v_domain.contains_value(v, tol) {
                return Ok((false, out));
            }
            if let Some(t) = approx_tol {
                let t = approx_tol3d(k, t);
                if v < v_domain.min() + t {
                    v = v_domain.min();
                }
                if v > v_domain.max() - t {
                    v = v_domain.max();
                }
            }
            let center = position.origin() + v * axis;
            let radius = self.radius(v).abs();
            let curves = plane.make_new_plane_ellipse_in_contact(
                k,
                other_domain,
                center,
                radius,
                radius,
                position.x_axis(),
                position.y_axis(),
                &step.u_interval(),
                tol,
                contact,
            )?;
            add_plane_ellipses(k, &mut out, curves)?;
        } else {
            let cone_angle = (self.semi_angle_deg() * (PI / 180.0)).abs();
            let plane_angle = PI / 2.0 - angle.abs();
            let zone_tol = zone_tols[0].unwrap_or(0.0).max(zone_tols[1].unwrap_or(0.0));
            let held = HeldGenerator {
                plane,
                other_domain,
                axis,
                normal,
                bottom,
                top,
                zone_tol,
                tol,
                ang_tol,
            };
            if !self.is_cylinder() && plane_angle < cone_angle + ang_tol {
                // Every other plane steep enough to cut the cone is traced in general, as
                // before.
                return Ok(match held.tangent_line(self)? {
                    Some(found) => (false, found),
                    None => (true, out),
                });
            }
            // Not upstream (#31988): a plane a hair off a cylinder's axis direction, past the
            // parallel test's angle above, that holds a generator of a face's wall within the
            // zone tolerance touches the wall along it, as a parallel plane a hair off the
            // wall does (WR-510). Its section is an ellipse whose major radius is the radius
            // over the angle (1.5e7 mm at 5e-7 rad and radius 7.55): trimmed to the face, a
            // hairpin round the generator, its tip's radius of curvature the radius squared
            // over the major (4e-6 mm), across a sliver no deeper than the tolerance; the
            // check refused it as a cusp. Bare surfaces keep upstream's ellipse.
            // A generator the plane's patch leaves out gives no line: the ellipse's crossings
            // inside the patch are still traced below.
            if self.is_cylinder() && zone_tol > 0.0 {
                if let Some(found) = held.tangent_line(self)? {
                    if !found.curves_3d.is_empty() {
                        return Ok((false, found));
                    }
                }
            }
            let vec = axis.cross(axis.cross(normal)).unitize_or_z();
            let start1 = bottom - bot_radius * vec;
            let end1 = top - self.top_radius() * vec;
            let line1 = end1 - start1;
            let len1 = line1.length();
            let Some(t1) = ignored(line_plane_intersect(start1, line1, plane_origin, normal))?
            else {
                return Ok((true, out));
            };
            let end1 = start1 + t1 * line1;
            let start2 = bottom + bot_radius * vec;
            let end2 = top + self.top_radius() * vec;
            let line2 = end2 - start2;
            let len2 = line2.length();
            let Some(t2) = ignored(line_plane_intersect(start2, line2, plane_origin, normal))?
            else {
                return Ok((true, out));
            };
            // Upstream compares these dimensionless parameters with line lengths.
            if (t1 < 0.0 - len1 && t2 < 0.0 - len2) || (t1 > 1.0 + len1 && t2 > 1.0 + len2) {
                return Ok((false, out));
            }
            let end2 = start2 + t2 * line2;
            let x = (end2 - end1) / 2.0;
            let center = end1 + x;
            let major = x.length();
            if is_zero(major) {
                add(
                    &mut out,
                    Curve::from(BSplineCurve::create_degenerate_curve(3, end1)?),
                    TsectCurveType::Touching,
                );
                return Ok((false, out));
            }
            let x = x.unitize_or_z();
            let y = normal.cross(x).unitize_or_z();
            let minor = if self.is_cylinder() {
                bot_radius
            } else {
                let vec = center - bottom;
                let t = vec.dot(axis);
                let radius = (self.top_radius() - bot_radius) * t / height + bot_radius;
                sqrt(radius * radius - (vec.length_squared() - t * t))
            };
            // The upstream call deliberately uses the natural domain here.
            let intervals = ellipse_trim_intervals(
                k,
                center,
                x,
                y,
                major,
                minor,
                Extent1d::from_min_max(0.0, 360.0),
                self,
                &self.rev().base().natural_uv_domain(),
                tol,
                Lies::OnWall,
            )?;
            for interval in intervals {
                let curves = plane.make_new_plane_ellipse_in_contact(
                    k,
                    other_domain,
                    center,
                    major,
                    minor,
                    x,
                    y,
                    &interval,
                    tol,
                    contact,
                )?;
                add_plane_ellipses(k, &mut out, curves)?;
            }
        }
        Ok((false, out))
    }

    /// Analytic intersection with another cone (including cylinders).
    /// Returns whether the general intersector is still required and all curves.
    ///
    /// # Errors
    /// Geometry errors, unfinished ellipse trimming or coincident-boundary handling.
    pub fn intersect_with_cone(
        &self,
        k: &Kernel,
        domain: &Extent2d,
        other: &Self,
        other_domain: &Extent2d,
        approx_tol: Option<f64>,
    ) -> Result<(bool, SurfaceIntersection)> {
        self.intersect_with_cone_on(k, domain, other, other_domain, approx_tol, [None, None])
    }

    /// [`Cone::intersect_with_cone`] with the common surfaces wrapping this cone and
    /// `other`, when the caller has them (their owners reach the boundary drops);
    /// bare copies are wrapped otherwise.
    fn intersect_with_cone_on(
        &self,
        k: &Kernel,
        domain: &Extent2d,
        other: &Self,
        other_domain: &Extent2d,
        approx_tol: Option<f64>,
        surfaces: [Option<&Surface>; 2],
    ) -> Result<(bool, SurfaceIntersection)> {
        let mut out = SurfaceIntersection::default();
        let more = self.intersect_with_cone_on_into(
            k,
            domain,
            other,
            other_domain,
            approx_tol,
            surfaces,
            &mut out,
        )?;
        Ok((more, out))
    }

    /// [`Self::intersect_with_cone_on`] into `out` (reset first). On an error `out` keeps what was
    /// appended before it, as upstream leaves its output arrays.
    fn intersect_with_cone_on_into(
        &self,
        k: &Kernel,
        domain: &Extent2d,
        other: &Self,
        other_domain: &Extent2d,
        approx_tol: Option<f64>,
        surfaces: [Option<&Surface>; 2],
        out: &mut SurfaceIntersection,
    ) -> Result<bool> {
        *out = SurfaceIntersection::default();
        if core::ptr::eq(self, other) {
            return Ok(false);
        }
        let box1 = bbox(k, self, domain)?;
        let mut box2 = bbox(k, other, other_domain)?;
        let size = box2.size();
        let tol = approx_tol.map_or_else(
            || EFF_ZERO_SQRT * (1.0 + size.length()),
            |t| approx_tol3d(k, t),
        );
        box2.expand_absolute(tol);
        if box1.are_disjoint(&box2, 0.0) {
            return Ok(false);
        }
        let height = self.height(k)?;
        let axis = self.rev().position().z_axis();
        let origin = self.rev().position().origin();
        let step = self.rev().step_uv_domain();
        let bottom = origin + step.v_min() * axis;
        let top = origin + step.v_max() * axis;
        let other_axis = other.rev().position().z_axis();
        let other_origin = other.rev().position().origin();
        let other_step = other.rev().step_uv_domain();
        let other_bottom = other_origin + other_step.v_min() * other_axis;
        let other_top = other_origin + other_step.v_max() * other_axis;
        let mut angle = axis.angle_between(other_axis)?;
        if angle > PI / 2.0 {
            angle = PI - angle;
        }
        if angle < EFF_ZERO_SQRT {
            let param = line_closest_point(bottom, axis, other_bottom);
            let point = bottom + param * axis;
            let distance = point.distance(other_bottom);
            let min_radius = min2(self.bot_radius(), self.top_radius());
            let max_radius = max2(self.bot_radius(), self.top_radius());
            let other_min_radius = min2(other.bot_radius(), other.top_radius());
            let other_max_radius = max2(other.bot_radius(), other.top_radius());
            if distance - tol > max_radius + other_max_radius
                || max_radius + tol < other_min_radius - distance
                || other_max_radius + tol < min_radius - distance
            {
                return Ok(false);
            }
            let param2 = line_closest_point(bottom, axis, other_top);
            if (param > height + tol && param2 > height + tol)
                || (param < 0.0 - tol && param2 < 0.0 - tol)
            {
                return Ok(false);
            }
            // walls a hair less than tangent touch where both are faces' (`within_contact_tol`)
            let faces = surfaces
                .iter()
                .all(|s| s.is_some_and(|s| s.owner_zone_tol_3d().is_some()));
            if !self.is_cylinder() || !other.is_cylinder() {
                if !faces || distance <= tol {
                    return Ok(true);
                }
                return parallel_walls_in_contact(k, self, domain, other, other_domain, tol, out);
            }
            // Face domains can be shorter than either underlying cylinder, where
            // upstream spans the full cylinders (WR-259). Work relative to
            // `bottom`, as the circle/line construction below does. STEP conversion
            // handles swapped UV and inside-out surfaces; projection also handles
            // the other cylinder's reversed axis.
            let trim = self.convert_domain_from_nurbs_to_step(k, domain)?;
            let other_trim = other.convert_domain_from_nurbs_to_step(k, other_domain)?;
            let mut min = trim.v_min() - step.v_min();
            let mut max = trim.v_max() - step.v_min();
            let other_trim_bottom = other_origin + other_trim.v_min() * other_axis;
            let other_trim_top = other_origin + other_trim.v_max() * other_axis;
            let other_param = line_closest_point(bottom, axis, other_trim_bottom);
            let other_param2 = line_closest_point(bottom, axis, other_trim_top);
            let other_min = min2(other_param, other_param2);
            let other_max = max2(other_param, other_param2);
            if other_min > max + tol || other_max < min - tol {
                return Ok(false);
            }
            if other_min > max - tol {
                min = max;
            }
            if other_max < min + tol {
                max = min;
            }
            if other_min > min && other_min <= max {
                min = other_min;
            }
            if other_max < max && other_max >= min {
                max = other_max;
            }
            if distance <= tol {
                // (the boundary calls take the clamped `*pdOptApproxTol3d`)
                let boundary_tol = approx_tol.map(|t| approx_tol3d(k, t));
                let (own_this, own_other);
                let this_surface = if let Some(s) = surfaces[0] {
                    s
                } else {
                    own_this = Surface::from(self.clone());
                    &own_this
                };
                let other_surface = if let Some(s) = surfaces[1] {
                    s
                } else {
                    own_other = Surface::from(other.clone());
                    &own_other
                };
                if let Some(first) = ignored(boundary_intersections(
                    k,
                    this_surface,
                    domain,
                    other_surface,
                    other_domain,
                    boundary_tol,
                ))? {
                    append(out, first);
                }
                let second = boundary_intersections(
                    k,
                    other_surface,
                    other_domain,
                    this_surface,
                    domain,
                    boundary_tol,
                );
                // Upstream overwrites the first status/needs-more with the second.
                let second = second?;
                append_boundary_intersections(k, out, second, tol)?;
                return Ok(false);
            }
            let start = bottom + param * axis;
            // walls a hair less than tangent touch along one line where both are faces'
            // (WR-787, #15429); bare surfaces keep upstream's two crossings
            let intersection = circle_coplanar_circle_intersect_in_contact(
                axis,
                start,
                self.bot_radius(),
                other_bottom,
                other.bot_radius(),
                tol,
                if faces { contact_tol_3d(k) } else { 0.0 },
            )?;
            let count = intersection.count();
            // (each point with whether the solve put it on both circles: a crossing is; a
            // tangent point is midway between the circles' nearest points)
            let points = match intersection {
                CircleCircle::None => Vec::new(),
                CircleCircle::Tangent(p) => vec![(p, false)],
                CircleCircle::Crossing(p, q) => vec![(p, true), (q, true)],
                CircleCircle::Coincident => return Ok(true),
            };
            // Axes within EFF_ZERO_SQRT are parallel here, but a move along `axis` leaves `other`
            // by that angle times the move, past `zero` (#15727): test on `other`'s generator.
            let other_along = if axis.dot(other_axis) < 0.0 {
                -other_axis
            } else {
                other_axis
            };
            for (point, on_both) in points {
                let line_point = point + (min - param) * axis;
                // Upstream tests the bottom end of the line, which lies outside a face
                // domain trimmed above the surface's own bottom, and skips the whole
                // line (a face of a cylinder cut by an earlier Boolean; upstream defect
                // WR-259). The middle of the clipped line lies within both faces' axial
                // ranges (to the tolerance); the inversions below decide the rest.
                let test_point = line_point + 0.5 * (max - min) * axis;
                let other_test_point = point + ((min - param) + 0.5 * (max - min)) * other_along;
                // `ParallelCrossingOnBoth` (#27195): a crossing is a point the circle solve
                // put on both cylinders' circles in the plane through `bottom` normal to
                // `axis`, and each test point runs from it along its own cylinder's axis, so
                // each lies on its cylinder by construction (up to the branch's own angle x
                // length, `angle < EFF_ZERO_SQRT`). Its inversions give the parameters only;
                // a membership test at `zero` here dropped both lines of two cylinders far
                // from the origin, whose turned points miss their generators by the
                // coordinates' rounding (1.5e-11 and 1.9e-11 against 1.1e-11), and the
                // bodies were never cut. A tangent point is not on both: walls in contact
                // (`circle_coplanar_circle_intersect_in_contact`) give the point midway
                // between the circles, half the overlap off each, and the membership test
                // still decides it, as before. So does a cylinder whose generator is not a
                // planar line (a record read with `planar_generator` off), for which the
                // closed form answers `None`: each surface on its own, as upstream. The
                // sweep and the face domains below still decide whether a line is kept.
                let zero =
                    EFF_ZERO * (1.0 + line_point.max_dimension()) + shifted_origin_rounding(k);
                let invert = |cone: &Self, point: Point3| -> Result<Option<ConeStepInversion>> {
                    let built_on = if on_both {
                        cone.step_parameters_built_on(k, point, zero)?
                    } else {
                        None
                    };
                    match built_on {
                        Some(inv) => Ok(Some(inv)),
                        None => intersection_inversion(cone, k, point, zero),
                    }
                };
                let (inv, other_inv) =
                    (invert(self, test_point)?, invert(other, other_test_point)?);
                let (Some(inv), Some(other_inv)) = (inv, other_inv) else {
                    continue;
                };
                if inv.location == LocationType::Exterior
                    || other_inv.location == LocationType::Exterior
                {
                    continue;
                }
                // (both statuses ignored upstream)
                let uv = nurbs_uv_status_ignored(self, k, inv.uv)?;
                let other_uv = nurbs_uv_status_ignored(other, k, other_inv.uv)?;
                if !domain.contains_point(uv, EFF_ZERO)
                    || !other_domain.contains_point(other_uv, EFF_ZERO)
                {
                    continue;
                }
                if max - min < tol {
                    add(
                        out,
                        Curve::from(BSplineCurve::create_degenerate_curve(3, line_point)?),
                        TsectCurveType::Touching,
                    );
                } else {
                    let curve = Line::bounded(
                        line_point,
                        axis,
                        &Extent1d::from_min_max(0.0, max - min),
                        &BoundedLineOptions {
                            scale: 1.0,
                            ..BoundedLineOptions::default()
                        },
                    );
                    add(
                        out,
                        Curve::from(curve),
                        if count == 1 {
                            TsectCurveType::Tangent
                        } else {
                            TsectCurveType::Crossing
                        },
                    );
                }
            }
        } else {
            let faces = surfaces
                .iter()
                .all(|s| s.is_some_and(|s| s.owner_zone_tol_3d().is_some()));
            if faces
                && self.is_cylinder()
                && other.is_cylinder()
                && crossed_walls_in_contact(k, self, domain, other, other_domain, tol, out)?
            {
                return Ok(false);
            }
            if !self.is_cylinder()
                || !other.is_cylinder()
                || (self.top_radius() - other.top_radius()).abs() > tol
            {
                return Ok(true);
            }
            let points = segment_segment_intersect(bottom, top, other_bottom, other_top, tol)?;
            let [point] = points.as_slice() else {
                return Ok(true);
            };
            let (vec1, vec2) = parallelogram_cross_vectors(
                axis,
                other_axis,
                self.top_radius(),
                other.top_radius(),
            )?;
            let x = axis.cross(other_axis).unitize()?;
            let mut degenerate = Vec::new();
            for (vec, checked) in [(vec1, true), (vec2, false)] {
                let radius = vec.length();
                let y = if checked {
                    vec.unitize()?
                } else {
                    vec.unitize_or_z()
                };
                for y in [y, -y] {
                    let mut frame = Axis2Placement::IDENTITY;
                    frame.set_canonical(*point, x, y)?;
                    add_ellipse_intervals_trimmed_to_two_cones(
                        k,
                        frame.origin(),
                        frame.x_axis(),
                        frame.y_axis(),
                        self.top_radius(),
                        radius,
                        Extent1d::from_min_max(0.0, 180.0),
                        self,
                        domain,
                        other,
                        other_domain,
                        tol,
                        &mut out.curves_3d,
                        &mut degenerate,
                    )?;
                }
            }
            let count = out.curves_3d.len();
            for curve in degenerate {
                let point = curve.evaluate_point(k, curve.natural_interval().min())?;
                let mut unique = true;
                for existing in out.curves_3d.iter().take(count) {
                    if ellipse_contains(k, existing, point)? {
                        unique = false;
                        break;
                    }
                }
                if unique {
                    out.curves_3d.push(curve);
                }
            }
            for _ in &out.curves_3d {
                out.surface1_uv_curves.push(None);
                out.surface2_uv_curves.push(None);
                out.curve_types.push(TsectCurveType::Crossing);
                out.deviations.push(0.0);
            }
        }
        Ok(false)
    }
}

/// World-coordinate rounding allowance when a boolean shifted far-from-origin operands back
/// near the origin (`TemporaryBrepTransform::shift_scale`):
///
/// Each cylinder carries world-scale quantization from rigid placement (`3` mul + `2` add +
/// `1` translate = `6` flops per coordinate) and the boolean's origin shift (`1` sub per
/// coordinate, `7` flops per coordinate; rounded to `8` including projection onto the common
/// plane). Both the axis origin and the generator endpoint carry this error (`2` points per
/// cylinder, Euclidean norm factor `sqrt(3) < 2`), and the tangent contact midpoint combines
/// two cylinders (`0.5 * (e_1 + e_2) + e_r`, at most `2 * sqrt(3) * gamma(8) * S < gamma(32) * S`
/// for `S = k.origin_shift_scale()`). Zero when no origin shift is active.
fn shifted_origin_rounding(k: &Kernel) -> f64 {
    crate::nurbs::math::gamma(32) * k.origin_shift_scale()
}

/// Not upstream (#31988): the walls of two cylinders whose axes are not parallel, both bounding
/// faces, that overlap past touching from outside by no more than the contact tolerance
/// (`within_contact_tol`, as parallel walls are read, WR-787) touch at one point: on the
/// axes' common perpendicular, midway between the walls. A traced curve would instead be the
/// small loop round that point inside which the walls lie within the overlap of each other (a
/// hole crossing the start of a round, 2e-6 past its tangent wall, cut one 11 µm across),
/// whose ends no edge beside it has.
///
/// Returns whether the contact was decided: `false` (and `out` untouched) where the walls
/// are apart, overlap past the tolerance or one lies inside the other, or the point is
/// outside either face, for the general intersection to decide.
fn crossed_walls_in_contact(
    k: &Kernel,
    a: &Cone,
    domain: &Extent2d,
    b: &Cone,
    other_domain: &Extent2d,
    tol: f64,
    out: &mut SurfaceIntersection,
) -> Result<bool> {
    let (oa, ua) = (a.rev().position().origin(), a.rev().position().z_axis());
    let (ob, ub) = (b.rev().position().origin(), b.rev().position().z_axis());
    let n = ua.cross(ub);
    let nn = n.dot(n);
    if nn <= EFF_ZERO {
        return Ok(false);
    }
    let w = ob - oa;
    let pa = oa + (w.cross(ub).dot(n) / nn) * ua;
    let pb = ob + (w.cross(ua).dot(n) / nn) * ub;
    let d = pa.distance(pb);
    let (ra, rb) = (a.bot_radius(), b.bot_radius());
    let overlap = ra + rb - d;
    let size = pa.max_dimension().max(pb.max_dimension()) + ra.max(rb);
    if overlap.is_nan()
        || overlap <= 0.0
        || d <= ra.max(rb)
        || !within_contact_tol(overlap, contact_tol_3d(k), size)
    {
        return Ok(false);
    }
    let point = pa + (ra - 0.5 * overlap) / d * (pb - pa);
    let zero = EFF_ZERO * (1.0 + point.max_dimension());
    for (cone, face, radius) in [(a, domain, ra), (b, other_domain, rb)] {
        let Some(inv) = intersection_inversion(cone, k, point, zero.max(overlap))? else {
            return Ok(false);
        };
        if inv.location == LocationType::Exterior {
            return Ok(false);
        }
        let uv = nurbs_uv_status_ignored(cone, k, inv.uv)?;
        if !face.contains_point(uv, tol.max(tol / radius.max(EFF_ZERO))) {
            return Ok(false);
        }
    }
    add(
        out,
        Curve::from(BSplineCurve::create_degenerate_curve(3, point)?),
        TsectCurveType::Touching,
    );
    Ok(true)
}

/// Not upstream: the walls of two cones with parallel axes, one of them not a cylinder, that
/// both bound faces, read by the contact rule (`within_contact_tol`, docs/booleans.md §6), as
/// the walls of parallel cylinders are. Every plane square to the axes cuts the walls in two
/// circles, whose radii are linear in the height and whose centres lie a fixed distance
/// apart, so the two ways they overlap past touching, `r1 + r2 - d` from outside and
/// `d - |r1 - r2|` one inside the other, are linear in the height, and the overlap, the
/// smaller of the two, is concave and piecewise linear: over the faces' common heights it is
/// greatest at an end or where a radius equals `d` or the radii are equal.
///
/// Where it is nowhere past the contact tolerance and greatest at an end, the walls cross
/// nowhere inside the faces: the end circles touch or are apart by
/// `circle_coplanar_circle_intersect_in_contact`, which reads the faces' end edges the same way,
/// and the walls touch at each end circle's touching point, along the generator between the two
/// when both ends touch. A traced curve would instead follow the thin lens in which the walls
/// lie within that tolerance of each other from one crossing of the end circles to the other
/// (a hole whose wall grazes a hollow cone's inner wall at its rim), whose ends the end edges'
/// touch does not have.
///
/// Returns whether the general intersection is still needed: where the overlap is past the
/// contact tolerance, greatest between the ends, or a radius is negative, and where the faces
/// share no more than one height (a drill's point against the other drill's wall, which meet
/// only at their rims, where the walls' own touching line ends).
fn parallel_walls_in_contact(
    k: &Kernel,
    cone: &Cone,
    domain: &Extent2d,
    other: &Cone,
    other_domain: &Extent2d,
    tol: f64,
    out: &mut SurfaceIntersection,
) -> Result<bool> {
    let axis = cone.rev().position().z_axis();
    let origin = cone.rev().position().origin();
    let other_axis = other.rev().position().z_axis();
    let other_origin = other.rev().position().origin();
    let trim = cone.convert_domain_from_nurbs_to_step(k, domain)?;
    let other_trim = other.convert_domain_from_nurbs_to_step(k, other_domain)?;
    // Heights along `axis` from `origin`, this cone's STEP v; the other's v at height `h` is
    // `(h - base) * sign`, its axis parallel or antiparallel.
    let base = line_closest_point(origin, axis, other_origin);
    let sign = if axis.dot(other_axis) < 0.0 {
        -1.0
    } else {
        1.0
    };
    let other_ends = [
        base + sign * other_trim.v_min(),
        base + sign * other_trim.v_max(),
    ];
    let low = max2(trim.v_min(), min2(other_ends[0], other_ends[1]));
    let high = min2(trim.v_max(), max2(other_ends[0], other_ends[1]));
    // Faces that share one height only meet at their end circles, where the walls next to
    // them decide the contact; that is left to the general intersection as before.
    if low.is_nan() || high.is_nan() || high - low <= tol {
        return Ok(true);
    }
    let circles = |h: f64| {
        let centre = origin + h * axis;
        let other_centre = other_origin + ((h - base) * sign) * other_axis;
        let gap = other_centre - centre;
        let distance = (gap - gap.dot(axis) * axis).length();
        (
            centre,
            cone.radius(h),
            other_centre,
            other.radius((h - base) * sign),
            distance,
        )
    };
    let overlap = |h: f64| {
        let (_, r1, _, r2, d) = circles(h);
        min2(r1 + r2 - d, d - (r1 - r2).abs())
    };
    let (_, r1_low, _, r2_low, d) = circles(low);
    let (_, r1_high, _, r2_high, _) = circles(high);
    if min2(min2(r1_low, r1_high), min2(r2_low, r2_high)) < 0.0 {
        return Ok(true);
    }
    // The breakpoints between the ends: a radius equal to the distance, or the radii equal.
    let slope1 = cone.tan_semi_angle();
    let slope2 = sign * other.tan_semi_angle();
    let mut inner = Vec::new();
    for (rate, offset) in [
        (slope1, r1_low - d),
        (slope2, r2_low - d),
        (slope1 - slope2, r1_low - r2_low),
    ] {
        if rate.abs() > 0.0 {
            let h = low - offset / rate;
            if h > low && h < high {
                inner.push(h);
            }
        }
    }
    let ends = max2(overlap(low), overlap(high));
    if inner.into_iter().any(|h| overlap(h) > ends) {
        return Ok(true);
    }
    let size = origin.max_dimension().max(other_origin.max_dimension())
        + max2(max2(r1_low, r1_high), max2(r2_low, r2_high))
        + max2(low.abs(), high.abs());
    let contact = contact_tol_3d(k);
    if !within_contact_tol(ends, contact, size) {
        return Ok(true);
    }
    let mut touches = Vec::new();
    for h in [low, high] {
        let (centre, r1, other_centre, r2, _) = circles(h);
        match circle_coplanar_circle_intersect_in_contact(
            axis,
            centre,
            r1,
            other_centre,
            r2,
            tol,
            contact,
        )? {
            CircleCircle::None => {}
            CircleCircle::Tangent(p) => touches.push(p),
            CircleCircle::Crossing(..) | CircleCircle::Coincident => return Ok(true),
        }
    }
    let (curve, kind, test_point) = match touches.as_slice() {
        [] => return Ok(false),
        [p] => (None, TsectCurveType::Touching, *p),
        [p, q] if p.distance(*q) < tol => (None, TsectCurveType::Touching, *p),
        [p, q] => {
            let length = p.distance(*q);
            let line = Line::bounded(
                *p,
                (*q - *p).unitize()?,
                &Extent1d::from_min_max(0.0, length),
                &BoundedLineOptions {
                    scale: 1.0,
                    ..BoundedLineOptions::default()
                },
            );
            (Some(line), TsectCurveType::Tangent, *p + 0.5 * (*q - *p))
        }
        _ => return Ok(true),
    };
    // Both walls must hold the touch: its heights are the faces' own, so only where it lies
    // round each axis is left to decide, to the tolerance the heights were matched with.
    let zero = EFF_ZERO * (1.0 + test_point.max_dimension()) + shifted_origin_rounding(k);
    let (Some(inv), Some(other_inv)) = (
        intersection_inversion(cone, k, test_point, zero)?,
        intersection_inversion(other, k, test_point, zero)?,
    ) else {
        return Ok(false);
    };
    if inv.location == LocationType::Exterior || other_inv.location == LocationType::Exterior {
        return Ok(false);
    }
    let uv = nurbs_uv_status_ignored(cone, k, inv.uv)?;
    let other_uv = nurbs_uv_status_ignored(other, k, other_inv.uv)?;
    if !domain.contains_point(uv, tol) || !other_domain.contains_point(other_uv, tol) {
        return Ok(false);
    }
    let curve = match curve {
        Some(line) => Curve::from(line),
        None => Curve::from(BSplineCurve::create_degenerate_curve(3, test_point)?),
    };
    add(out, curve, kind);
    Ok(false)
}

// The native intersection ignores STEPInversion's status, then skips an
// EXTERIOR classification. The one local error below is exactly the generator
// solve's empty-result branch: it explicitly writes EXTERIOR before returning
// SM_ERR. No UV coordinate is fabricated or consumed on that branch.
// Start-plane transform errors still propagate (see the module Deviations), which
// is what the SolidCraft fork does (tangency-labs/smlib dfc7cb6, `SER` unless
// `STEPInversionAnswered`; WR-662).
fn intersection_inversion(
    cone: &Cone,
    k: &Kernel,
    point: Point3,
    tol: f64,
) -> Result<Option<ConeStepInversion>> {
    match cone.step_inversion(k, point, tol, None) {
        Ok(inversion) => Ok(Some(inversion)),
        // rotated point not on the generator (its cause, `PointNotOnGenerator`)
        Err(e) if crate::surface::surf_of_revolution::p2::is_off_generator(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// `ConvertUVFromSTEPToNURBS(StepUV, NurbUV)` with its status ignored
/// (`SmCone.cpp:2966-2967`). `NurbUV` is a default `SmPoint2d`, both coordinates
/// `SM_UNDEF_DOUBLE`. A failed polar conversion returns before the height is
/// converted, so `x` holds what the converter had written (`SM_UNDEF_DOUBLE` when
/// nothing) and `y` stays `SM_UNDEF_DOUBLE`; the caller's domain test then decides.
/// Unported and a missing polar curve (a `NULL` dereference upstream) propagate.
fn nurbs_uv_status_ignored(cone: &Cone, k: &Kernel, step_uv: Point2) -> Result<Point2> {
    match cone.convert_uv_from_step_to_nurbs(k, step_uv) {
        Ok(uv) => Ok(uv),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(e) => {
            let circle = cone.rev().polar_curve().ok_or(e)?;
            let x = cone
                .rev()
                .polar
                .convert_to_nurbs_parameter_or_written(k, circle, step_uv.x, 0.0)?;
            Ok(Point2::new(x.unwrap_or(UNDEF_DOUBLE), UNDEF_DOUBLE))
        }
    }
}

fn ellipse_contains(k: &Kernel, curve: &Curve, point: Point3) -> Result<bool> {
    let CurveKind::Ellipse(ellipse) = curve.kind() else {
        return Err(SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "a curve compared is not an ellipse, though both callers compare only \
                      the ellipse arcs the cone/cone branch built",
            },
        ));
    };
    Ok(ellipse.step_inversion(k, point, true, 0.0).1 != Some(CurveLocationType::Exterior))
}

fn add_ellipse_intervals_trimmed_to_two_cones(
    k: &Kernel,
    center: Point3,
    x: Vec3,
    y: Vec3,
    rx: f64,
    ry: f64,
    angles: Extent1d,
    cone: &Cone,
    domain: &Extent2d,
    other: &Cone,
    other_domain: &Extent2d,
    tol: f64,
    curves: &mut Vec<Curve>,
    degenerate: &mut Vec<Curve>,
) -> Result<()> {
    let zero_ang = EFF_ZERO * 100.0 * (1.0 + 360.0);
    let intervals = ellipse_trim_intervals(
        k,
        center,
        x,
        y,
        rx,
        ry,
        angles,
        cone,
        domain,
        tol,
        Lies::OnWall,
    )?;
    let other_intervals = ellipse_trim_intervals(
        k,
        center,
        x,
        y,
        rx,
        ry,
        angles,
        other,
        other_domain,
        tol,
        Lies::Beside,
    )?;
    for interval in intervals {
        for other_interval in &other_intervals {
            for intersection in interval.intersect_periodic(other_interval, 360.0, false)? {
                if intersection.length() < zero_ang {
                    let angle = intersection.min();
                    let cos = det::cos(angle * PI / 180.0);
                    let sin = det::sin(angle * PI / 180.0);
                    let point = center + rx * cos * x + y * sin * ry;
                    let mut unique = true;
                    for existing in degenerate.iter() {
                        let old = existing.evaluate_point(k, existing.natural_interval().min())?;
                        let zero = EFF_ZERO * 100.0 * (1.0 * point.max_dimension());
                        if old.distance(point) < zero {
                            unique = false;
                            break;
                        }
                    }
                    if unique {
                        for existing in curves.iter() {
                            if ellipse_contains(k, existing, point)? {
                                unique = false;
                                break;
                            }
                        }
                    }
                    if unique {
                        degenerate.push(Curve::from(BSplineCurve::create_degenerate_curve(
                            3, point,
                        )?));
                    }
                } else {
                    curves.push(Curve::from(Ellipse::new(
                        k,
                        center,
                        x,
                        y,
                        intersection,
                        rx,
                        ry,
                        &EllipseOptions::default(),
                    )?));
                }
            }
        }
    }
    Ok(())
}

impl Revolved for Cone {
    fn as_surf_of_revolution(&self) -> &SurfOfRevolution {
        self.rev()
    }
    fn convert_domain_from_nurbs_to_step(&self, k: &Kernel, domain: &Extent2d) -> Result<Extent2d> {
        crate::surface::surface::p1::convert_domain_from_nurbs_to_step_with(domain, |uv| {
            self.convert_uv_from_nurbs_to_step(k, uv)
        })
    }
}

impl Cone {
    /// Global analytic dispatch, followed by the supplied general intersector when
    /// the analytic routine requests it. The callback must retain cone dispatch;
    /// converting the cone to its revolution base loses overrides.
    ///
    /// # Errors
    /// Errors from the selected analytic routine or the general callback.
    pub fn global_surface_intersect_with<'a>(
        &'a self,
        k: &'a Kernel,
        domain: &'a Extent2d,
        other: IntersectTarget<'a>,
        other_domain: &'a Extent2d,
        use_surface_edges: [bool; 2],
        approx_tol_3d: Option<f64>,
        ang_tol_rad: Option<f64>,
        general: impl FnOnce(GeneralIntersectionRequest<'a>) -> Result<SurfaceIntersection>,
    ) -> Result<SurfaceIntersection> {
        self.global_surface_intersect_on(
            None,
            k,
            domain,
            other,
            other_domain,
            use_surface_edges,
            approx_tol_3d,
            ang_tol_rad,
            general,
        )
    }

    /// [`Cone::global_surface_intersect_with`] for the common surface `this` wrapping
    /// this cone (`None` wraps a bare copy where the boundary path needs one).
    ///
    /// # Errors
    /// Those of [`Cone::global_surface_intersect_with`].
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn global_surface_intersect_on<'a>(
        &'a self,
        this: Option<&'a Surface>,
        k: &'a Kernel,
        domain: &'a Extent2d,
        other: IntersectTarget<'a>,
        other_domain: &'a Extent2d,
        use_surface_edges: [bool; 2],
        approx_tol_3d: Option<f64>,
        ang_tol_rad: Option<f64>,
        general: impl FnOnce(GeneralIntersectionRequest<'a>) -> Result<SurfaceIntersection>,
    ) -> Result<SurfaceIntersection> {
        let mut out = SurfaceIntersection::default();
        self.global_surface_intersect_on_into(
            this,
            k,
            domain,
            other,
            other_domain,
            use_surface_edges,
            approx_tol_3d,
            ang_tol_rad,
            |req, out| {
                *out = general(req)?;
                Ok(())
            },
            &mut out,
        )?;
        Ok(out)
    }

    /// [`Cone::global_surface_intersect_on`] into `out` (upstream's output arrays). On an
    /// error `out` keeps what the failing special case (or `general`, which fills it)
    /// appended before it, as upstream leaves its output arrays; the general
    /// intersection resets them first.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn global_surface_intersect_on_into<'a, G>(
        &'a self,
        this: Option<&'a Surface>,
        k: &'a Kernel,
        domain: &'a Extent2d,
        other: IntersectTarget<'a>,
        other_domain: &'a Extent2d,
        use_surface_edges: [bool; 2],
        approx_tol_3d: Option<f64>,
        ang_tol_rad: Option<f64>,
        general: G,
        out: &mut SurfaceIntersection,
    ) -> Result<()>
    where
        G: FnOnce(GeneralIntersectionRequest<'a>, &mut SurfaceIntersection) -> Result<()>,
    {
        // (each special case resets the outputs on entry)
        *out = SurfaceIntersection::default();
        let other_surface = match other {
            IntersectTarget::Surface(s) => Some(s),
            _ => None,
        };
        let target = match other {
            IntersectTarget::Surface(s) => match s.kind() {
                SurfaceKind::Plane(p) => IntersectTarget::Plane(p),
                SurfaceKind::SurfOfRevolution(r) => IntersectTarget::Revolution(r),
                SurfaceKind::Cone(c) => IntersectTarget::Cone(c.as_ref()),
                SurfaceKind::Sphere(s) => IntersectTarget::Sphere(s.as_ref()),
                SurfaceKind::SurfOfExtrusion(e) => IntersectTarget::Extrusion(e.as_ref()),
                _ => other,
            },
            _ => other,
        };
        let needs_more = match target {
            IntersectTarget::Plane(p) => {
                // the zone tolerances of this cone's face and of the plane's (WR-510)
                let (more, found) = self.intersect_with_plane_owned(
                    k,
                    domain,
                    p,
                    PlaneOwner::NoFace,
                    other_domain,
                    approx_tol_3d,
                    [
                        this.and_then(Surface::owner_zone_tol_3d),
                        other_surface.and_then(Surface::owner_zone_tol_3d),
                    ],
                )?;
                *out = found;
                more
            }
            IntersectTarget::Cone(c) if matches!(c.type_code(), CONE_TYPE | CYLINDER_TYPE) => self
                .intersect_with_cone_on_into(
                    k,
                    domain,
                    c,
                    other_domain,
                    approx_tol_3d,
                    [this, other_surface],
                    out,
                )?,
            // the other surface's first surface is this one: its UV curves are swapped,
            // also in a partial output
            IntersectTarget::Revolution(r) => {
                let contact = crate::surface::surf_of_revolution::p3::revolved_contact_tol(
                    k,
                    [this, other_surface],
                );
                let more = r.intersect_with_cone_into(
                    k,
                    other_domain,
                    self,
                    domain,
                    approx_tol_3d,
                    contact,
                    out,
                );
                core::mem::swap(&mut out.surface1_uv_curves, &mut out.surface2_uv_curves);
                more?
            }
            IntersectTarget::Sphere(s) => {
                let more =
                    s.intersect_with_cone_into(k, other_domain, self, domain, approx_tol_3d, out);
                core::mem::swap(&mut out.surface1_uv_curves, &mut out.surface2_uv_curves);
                more?
            }
            IntersectTarget::Extrusion(e) if self.is_cylinder() => {
                let r = e.intersect_with_cylinder(k, self, approx_tol_3d)?;
                *out = SurfaceIntersection {
                    curves_3d: r.curves_3d,
                    surface1_uv_curves: r.surface2_uv_curves,
                    surface2_uv_curves: r.surface1_uv_curves,
                    curve_types: r.curve_types,
                    deviations: r.deviations,
                };
                r.needs_more_intersections
            }
            _ => true,
        };
        if needs_more {
            // DoIntersection resets every native output before its general solve.
            *out = SurfaceIntersection::default();
            general(
                GeneralIntersectionRequest {
                    kernel: k,
                    cone: self,
                    domain,
                    other,
                    other_domain,
                    use_surface_edges,
                    approx_tol_3d,
                    ang_tol_rad,
                },
                out,
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cylinder(k: &Kernel, origin: Vec3, reverse: bool, swap: bool, inside: bool) -> Cone {
        let mut c = Cone::new_cylinder_bounded(
            origin,
            Vec3::X,
            if reverse { -Vec3::Y } else { Vec3::Y },
            5.0,
            0.0,
            360.0,
            12.0,
            swap,
            inside,
            false,
        );
        c.make_nurb(k).unwrap();
        c
    }

    #[test]
    fn full_turn_sweep_keeps_generators_beside_the_seam() {
        for end in [450.0, 449.0] {
            let cone = Cone::new_cylinder_bounded(
                Vec3::ZERO,
                Vec3::X,
                Vec3::Y,
                4.0,
                90.0,
                end,
                2.0,
                false,
                false,
                false,
            );
            for gap in [5e-6, 1e-7, 1e-8] {
                // The radial frame is (X, Y), with axis Z. On a radius-four
                // circle, x = gap gives theta = 90 - asin(gap / 4) degrees.
                // At gap = 5e-6 this is about 89.99992838 degrees: outside
                // [90, 449], even modulo 360, but inside the full turn.
                // The smaller gaps are also outside by more than 3.6e-8 degrees.
                let direction = Vec3::new(gap, sqrt(16.0 - gap * gap), 0.0);
                assert_eq!(
                    angle_in_sweep(&cone, Vec3::Z, direction, 3.6e-8).unwrap(),
                    end == 450.0,
                    "gap={gap}, end={end}"
                );
            }
        }
    }

    /// tangency-labs/solidcraft#40994: cylinders about z and about y, their radii (5) and their
    /// axes 4.9e-6 apart with a tolerance of 5e-6, meet in two whole ellipses wherever the
    /// second's seam is: two full turns about the first's axis. With the seam opposite the side where the walls
    /// are 9.8e-6 apart, none was left.
    #[test]
    fn near_equal_cylinders_meet_in_both_ellipses_wherever_the_seam_is() {
        let k = Kernel::default();
        let rod = |origin: Vec3, x: Vec3, y: Vec3, radius: f64| {
            let mut c = Cone::new_cylinder_bounded(
                origin, x, y, radius, 0.0, 360.0, 40.0, false, false, false,
            );
            c.make_nurb(&k).unwrap();
            c
        };
        let first = rod(Vec3::new(0.0, 0.0, -20.0), Vec3::X, Vec3::Y, 5.0);
        let domain = first.rev().base().natural_uv_domain();
        for (wider, miss) in [(4.9e-6, 4.9e-6), (4.9e-6, -4.9e-6), (-4.9e-6, 4.9e-6)] {
            for turn in 0..36_u8 {
                let (s, c) = det::sin_cos(PI * f64::from(turn) / 18.0);
                let (x, y) = (Vec3::new(c, 0.0, s), Vec3::new(s, 0.0, -c));
                let origin = Vec3::new(miss, -20.0, 0.0);
                let second = rod(origin, x, y, 5.0 + wider);
                let over = second.rev().base().natural_uv_domain();
                let (more, found) = first
                    .intersect_with_cone(&k, &domain, &second, &over, Some(5e-6))
                    .unwrap();
                assert!(!more, "{wider:e} {miss:e} {turn}");
                // the turn each curve makes about the first's axis, in steps of its parameter
                let mut swept = 0.0;
                for curve in &found.curves_3d {
                    let over = curve.natural_interval();
                    let at = |i: u8| {
                        let t = over.min() + f64::from(i) / 64.0 * over.length();
                        curve.evaluate_point(&k, t).unwrap()
                    };
                    for i in 0..64 {
                        let (p, q) = (at(i), at(i + 1));
                        let (cross, dot) = (p.x * q.y - p.y * q.x, p.x * q.x + p.y * q.y);
                        swept += det::atan2(cross, dot).abs();
                    }
                }
                assert!(
                    (swept - 4.0 * PI).abs() < 1e-6,
                    "{wider:e} {miss:e} {turn}: {swept}"
                );
            }
        }
    }

    fn axial_domain(k: &Kernel, c: &Cone, min: f64, max: f64) -> Extent2d {
        let step = c.rev().step_uv_domain();
        Extent2d::from_points(
            c.convert_uv_from_step_to_nurbs(k, Point2::new(step.u_min(), min))
                .unwrap(),
            c.convert_uv_from_step_to_nurbs(k, Point2::new(step.u_max(), max))
                .unwrap(),
        )
    }

    /// `count` lines along z from `z_min` to `z_max`, both ends on both cylinders `on`.
    fn assert_axial_lines(
        out: &SurfaceIntersection,
        on: [&Cone; 2],
        count: usize,
        z_min: f64,
        z_max: f64,
    ) {
        assert_eq!(out.curves_3d.len(), count);
        for curve in &out.curves_3d {
            let CurveKind::Line(line) = curve.kind() else {
                panic!("expected an analytic line");
            };
            let interval = line.natural_interval();
            let start = line.evaluate_point(interval.min());
            let end = line.evaluate_point(interval.max());
            assert!(
                (start.z.min(end.z) - z_min).abs() < 1e-10,
                "{start:?} {end:?}"
            );
            assert!(
                (start.z.max(end.z) - z_max).abs() < 1e-10,
                "{start:?} {end:?}"
            );
            assert!((start.x - end.x).abs() < 1e-10);
            assert!((start.y - end.y).abs() < 1e-10);
            for p in [start, end] {
                for c in on {
                    let origin = c.rev().position().origin();
                    let r = det::hypot(p.x - origin.x, p.y - origin.y);
                    assert!((r - c.bot_radius()).abs() < 1e-9, "{p:?}");
                }
            }
        }
    }

    #[test]
    fn issue711_overlapping_holes_keep_both_trimmed_intersections() {
        let k = Kernel::default();
        let a = cylinder(&k, Vec3::new(6.0, 0.0, -1.0), false, false, false);
        let b = cylinder(&k, Vec3::new(3.0, 5.196, -1.0), false, false, false);
        let da = axial_domain(&k, &a, 1.0, 11.0);
        let db = b.rev().base().natural_uv_domain();
        for (a, da, b, db) in [(&a, da, &b, db), (&b, db, &a, da)] {
            let (more, out) = a.intersect_with_cone(&k, &da, b, &db, Some(1e-7)).unwrap();
            assert!(!more);
            assert_axial_lines(&out, [a, b], 2, 0.0, 10.0);
            assert_eq!(out.curve_types, vec![TsectCurveType::Crossing; 2]);
        }
    }

    /// tangency-labs/solidcraft#15727: with one axis 5e-12 rad off, the holes of the issue711 test
    /// still cross in both lines, in either order; both were dropped and the cut came back empty.
    #[test]
    fn cylinders_a_hair_off_parallel_keep_both_crossing_lines() {
        let k = Kernel::default();
        let a = cylinder(&k, Vec3::new(6.0, 0.0, -1.0), false, false, false);
        let mut b = Cone::new_cylinder_bounded(
            Vec3::new(3.0, 5.196, -1.0),
            Vec3::new(1.0, 0.0, -5e-12),
            Vec3::Y,
            5.0,
            0.0,
            360.0,
            12.0,
            false,
            false,
            false,
        );
        b.make_nurb(&k).unwrap();
        let da = axial_domain(&k, &a, 1.0, 11.0);
        let db = b.rev().base().natural_uv_domain();
        for (a, da, b, db) in [(&a, da, &b, db), (&b, db, &a, da)] {
            let (more, out) = a.intersect_with_cone(&k, &da, b, &db, Some(1e-7)).unwrap();
            assert!(!more);
            assert_axial_lines(&out, [a, b], 2, 0.0, 10.0);
            assert_eq!(out.curve_types, vec![TsectCurveType::Crossing; 2]);
        }
    }

    /// #27195: a cylinder read with its generator flagged non-planar has no closed-form
    /// inversion for a point built on it, and the parallel branch inverts its crossing
    /// points with the tested inversion, as upstream: the issue711 holes, either or both
    /// so flagged, still cross in both lines, in either order.
    #[test]
    fn parallel_cylinders_flagged_non_planar_keep_both_crossing_lines() {
        let k = Kernel::default();
        for flags in 1..4 {
            let mut a = cylinder(&k, Vec3::new(6.0, 0.0, -1.0), false, false, false);
            let mut b = cylinder(&k, Vec3::new(3.0, 5.196, -1.0), false, false, false);
            a.rev.planar_generator = flags & 1 == 0;
            b.rev.planar_generator = flags & 2 == 0;
            let da = axial_domain(&k, &a, 1.0, 11.0);
            let db = b.rev().base().natural_uv_domain();
            for (a, da, b, db) in [(&a, da, &b, db), (&b, db, &a, da)] {
                let (more, out) = a.intersect_with_cone(&k, &da, b, &db, Some(1e-7)).unwrap();
                assert!(!more, "flags={flags}");
                assert_axial_lines(&out, [a, b], 2, 0.0, 10.0);
                assert_eq!(
                    out.curve_types,
                    vec![TsectCurveType::Crossing; 2],
                    "flags={flags}"
                );
            }
        }
    }

    #[test]
    fn issue711_axial_trims_respect_both_parameterizations_and_axis_directions() {
        let k = Kernel::default();
        for flags in 0..32 {
            let reverse = flags & 16 != 0;
            let a = cylinder(&k, Vec3::ZERO, false, flags & 1 != 0, flags & 2 != 0);
            let b = cylinder(
                &k,
                Vec3::new(6.0, 0.0, if reverse { 12.0 } else { 0.0 }),
                reverse,
                flags & 4 != 0,
                flags & 8 != 0,
            );
            let da = axial_domain(&k, &a, 1.0, 9.0);
            let db = if reverse {
                axial_domain(&k, &b, 2.0, 9.0)
            } else {
                axial_domain(&k, &b, 3.0, 10.0)
            };
            let (more, out) = a.intersect_with_cone(&k, &da, &b, &db, Some(1e-7)).unwrap();
            assert!(!more, "flags={flags}");
            assert_axial_lines(&out, [&a, &b], 2, 3.0, 9.0);
            assert_eq!(out.curve_types, vec![TsectCurveType::Crossing; 2]);
        }
    }

    #[test]
    fn issue711_upper_trim_shortens_lines_and_tangent_lines() {
        let k = Kernel::default();
        let a = cylinder(&k, Vec3::ZERO, false, false, false);
        for (offset, count, kind) in [
            (6.0, 2, TsectCurveType::Crossing),
            (10.0, 1, TsectCurveType::Tangent),
        ] {
            let b = cylinder(&k, Vec3::new(offset, 0.0, 0.0), false, false, false);
            for (end_a, end_b) in [(4.0, 12.0), (12.0, 4.0)] {
                let da = axial_domain(&k, &a, 0.0, end_a);
                let db = axial_domain(&k, &b, 0.0, end_b);
                let (more, out) = a.intersect_with_cone(&k, &da, &b, &db, Some(1e-7)).unwrap();
                assert!(!more);
                assert_axial_lines(&out, [&a, &b], count, 0.0, 4.0);
                assert_eq!(out.curve_types, vec![kind; count]);
            }
        }
    }

    #[test]
    fn issue711_lines_end_where_either_face_ends() {
        let k = Kernel::default();
        let a = cylinder(&k, Vec3::ZERO, false, false, false);
        let b = cylinder(&k, Vec3::new(6.0, 0.0, 0.0), false, false, false);
        // The full line's bottom (0) and middle (6) are both outside this
        // overlap: the lines are clipped to the faces and tested inside them.
        let da = axial_domain(&k, &a, 1.0, 4.0);
        let db = axial_domain(&k, &b, 2.0, 5.0);
        let (more, out) = a.intersect_with_cone(&k, &da, &b, &db, Some(1e-7)).unwrap();
        assert!(!more);
        assert_axial_lines(&out, [&a, &b], 2, 2.0, 4.0);
        assert_eq!(out.curve_types, vec![TsectCurveType::Crossing; 2]);
        // A line's bottom in both faces does not make it run on past the
        // shorter face's top.
        let da = axial_domain(&k, &a, 0.0, 4.0);
        let db = b.rev().base().natural_uv_domain();
        let (more, out) = a.intersect_with_cone(&k, &da, &b, &db, Some(1e-7)).unwrap();
        assert!(!more);
        assert_axial_lines(&out, [&a, &b], 2, 0.0, 4.0);
        assert_eq!(out.curve_types, vec![TsectCurveType::Crossing; 2]);
    }

    #[test]
    fn issue711_axial_disjoint_and_touching_domains() {
        let k = Kernel::default();
        let a = cylinder(&k, Vec3::ZERO, false, false, false);
        let b = cylinder(&k, Vec3::new(6.0, 0.0, 0.0), false, false, false);
        let da = axial_domain(&k, &a, 1.0, 4.0);
        for (start_b, count) in [(5.0, 0), (4.0, 2)] {
            let db = axial_domain(&k, &b, start_b, 9.0);
            let (more, out) = a.intersect_with_cone(&k, &da, &b, &db, Some(1e-7)).unwrap();
            assert!(!more);
            assert_eq!(out.curves_3d.len(), count);
            assert_eq!(out.curve_types, vec![TsectCurveType::Touching; count]);
            for curve in &out.curves_3d {
                let p = curve
                    .evaluate_point(&k, curve.natural_interval().min())
                    .unwrap();
                assert!((p.z - 4.0).abs() < 1e-10);
            }
        }
    }

    #[test]
    fn issue711_trimmed_cylinder_with_nonzero_step_origin() {
        let k = Kernel::default();
        let mut a = cylinder(&k, Vec3::ZERO, false, false, false);
        let da = axial_domain(&k, &a, 2.0, 10.0);
        a.trim_with_domain(&k, &da).unwrap();
        assert!((a.rev().step_uv_domain().v_min() - 2.0).abs() < 1e-10);
        let b = cylinder(&k, Vec3::new(6.0, 0.0, 0.0), false, false, false);
        let da = axial_domain(&k, &a, 3.0, 9.0);
        let db = axial_domain(&k, &b, 4.0, 11.0);
        let (more, out) = a.intersect_with_cone(&k, &da, &b, &db, Some(1e-7)).unwrap();
        assert!(!more);
        assert_axial_lines(&out, [&a, &b], 2, 4.0, 9.0);
    }

    #[test]
    fn issue711_coaxial_faces_apart_along_the_axis_share_nothing() {
        let k = Kernel::default();
        let a = cylinder(&k, Vec3::ZERO, false, false, false);
        let b = cylinder(&k, Vec3::ZERO, false, false, false);
        let da = axial_domain(&k, &a, 0.0, 4.0);
        let db = axial_domain(&k, &b, 6.0, 10.0);
        let (more, out) = a.intersect_with_cone(&k, &da, &b, &db, Some(1e-7)).unwrap();
        assert!(!more);
        assert!(out.curves_3d.is_empty());
        // Overlapping faces still take the coincident-surface boundary curves,
        // all on the common wall.
        let db = axial_domain(&k, &b, 2.0, 10.0);
        let (_, out) = a.intersect_with_cone(&k, &da, &b, &db, Some(1e-7)).unwrap();
        assert!(!out.curves_3d.is_empty());
        for curve in &out.curves_3d {
            let n = curve.natural_interval();
            for t in [n.min(), 0.5 * (n.min() + n.max()), n.max()] {
                let p = curve.evaluate_point(&k, t).unwrap();
                assert!((det::hypot(p.x, p.y) - 5.0).abs() < 1e-7, "{p:?}");
            }
        }
    }

    /// A cone whose y axis is zero has no polar converter (upstream dereferences
    /// `NULL`): converting its face domain refuses the intersection.
    #[test]
    fn parallel_cylinders_without_polar_converter_refuse() {
        let k = Kernel::default();
        let mut a = Cone::new_bounded(
            Vec3::ZERO,
            Vec3::X,
            Vec3::ZERO,
            1.5628,
            1.5628,
            0.0,
            360.0,
            1.1078,
            false,
            true,
            false,
        );
        a.make_nurb(&k).unwrap();
        let mut b = Cone::new_bounded(
            Vec3::new(0.0, 0.5539, 0.5539),
            Vec3::X,
            Vec3::Z,
            1.5628,
            1.5628,
            0.0,
            360.0,
            1.1078,
            false,
            false,
            false,
        );
        b.make_nurb(&k).unwrap();
        let da = a.rev().base().natural_uv_domain();
        let db = b.rev().base().natural_uv_domain();
        assert!(a.intersect_with_cone(&k, &da, &b, &db, Some(1e-7)).is_err());
    }

    /// Section of the radius-3 cylinder along z by the plane `x = d`, parallel to its axis,
    /// the plane owned as `owner` and the zone tolerances `zone_tols` (cone, plane).
    fn wall_section(
        k: &Kernel,
        c: &Cone,
        d: f64,
        owner: PlaneOwner,
        zone_tols: [Option<f64>; 2],
    ) -> SurfaceIntersection {
        let wall = axial_domain(k, c, 0.0, 12.0);
        wall_section_within(k, c, d, owner, zone_tols, &wall, -20.0)
    }

    /// [`wall_section`] with the requested part of the wall, `wall`, and the plane's patch
    /// from `y_min` up (to 20, and 20 either way along z).
    fn wall_section_within(
        k: &Kernel,
        c: &Cone,
        d: f64,
        owner: PlaneOwner,
        zone_tols: [Option<f64>; 2],
        wall: &Extent2d,
        y_min: f64,
    ) -> SurfaceIntersection {
        let plane = Plane::from_normal(Vec3::new(d, 0.0, 0.0), Vec3::X);
        // the patch's corners in the plane's own coordinates
        let (origin, u, v) = (
            plane.position().origin(),
            plane.position().x_axis(),
            plane.position().y_axis(),
        );
        let corners = [(y_min, -20.0), (y_min, 20.0), (20.0, -20.0), (20.0, 20.0)]
            .map(|(y, z)| Vec3::new(d, y, z) - origin)
            .map(|p| (p.dot(u), p.dot(v)));
        let low = |pick: fn(&(f64, f64)) -> f64| corners.iter().map(pick).fold(f64::MAX, f64::min);
        let high = |pick: fn(&(f64, f64)) -> f64| corners.iter().map(pick).fold(f64::MIN, f64::max);
        let plane_domain = Extent2d::from_points(
            Point2::new(low(|c| c.0), low(|c| c.1)),
            Point2::new(high(|c| c.0), high(|c| c.1)),
        );
        let (more, out) = c
            .intersect_with_plane_owned(k, wall, &plane, owner, &plane_domain, None, zone_tols)
            .unwrap();
        assert!(!more);
        out
    }

    /// The cone from radius 4 at z = 0 to radius 2 at z = 6 (axis z). Its generator from
    /// (4, 0, 0) to (2, 0, 6) runs along g = (-2, 0, 6); the plane holding it and the rim's
    /// tangent y there has the normal g x y, along (3, 0, 1). That plane touches the cone
    /// along the generator: one tangent line, its ends on the generator's ends, decided in
    /// closed form. The same plane moved 0.5 off the cone, clear of it, still goes to the
    /// general intersection, as every plane steep enough to cut a cone did before.
    #[test]
    fn a_plane_holding_a_cone_generator_touches_it_along_that_line() {
        let k = Kernel::default();
        let mut c = Cone::new_bounded(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            4.0,
            2.0,
            0.0,
            360.0,
            6.0,
            false,
            false,
            false,
        );
        c.make_nurb(&k).unwrap();
        let normal = Vec3::new(3.0, 0.0, 1.0).unitize_or_z();
        let plane_domain = Extent2d::from_bounds(-20.0, -20.0, 20.0, 20.0);
        let cut = |at: Vec3| {
            let plane = Plane::from_normal(at, normal);
            c.intersect_with_plane_owned(
                &k,
                &axial_domain(&k, &c, 0.0, 6.0),
                &plane,
                PlaneOwner::NoFace,
                &plane_domain,
                None,
                [None, None],
            )
            .unwrap()
        };
        let (more, out) = cut(Vec3::new(4.0, 0.0, 0.0));
        assert!(!more);
        assert_eq!(out.curve_types, vec![TsectCurveType::Tangent]);
        let CurveKind::Line(line) = out.curves_3d[0].kind() else {
            panic!("expected an analytic line");
        };
        let ivl = line.natural_interval();
        let mut ends = [
            line.evaluate_point(ivl.min()),
            line.evaluate_point(ivl.max()),
        ];
        ends.sort_by(|a, b| a.z.total_cmp(&b.z));
        for (p, want) in ends
            .iter()
            .zip([Vec3::new(4.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 6.0)])
        {
            assert!((*p - want).length() < 1e-9, "{p:?} against {want:?}");
        }
        let (more, out) = cut(Vec3::new(4.0, 0.0, 0.0) + 0.5 * normal);
        assert!(more && out.curves_3d.is_empty());
    }

    /// The plane of the test above dipped 5e-8 into the cone (toward its axis), cut at a
    /// tolerance of 1e-7. Within a cross-section it dips in by e / c = 5e-8 * sqrt(10) / 3
    /// (c = 3 / sqrt(10), the cosine of its tilt from the axis), so at z = 0 it cuts the rim of
    /// radius 4 in a chord whose ends lie sqrt(2 * 4 * 5.27e-8) = 6.5e-4 from the generator:
    /// two crossing curves, 6500 times the tolerance apart, are not one tangent line, and the
    /// plane goes to the general intersection. Exactly on the generator it is the tangent line
    /// at that tolerance too. Against a face whose zone tolerance is 1e-7, the dip is within
    /// the zone, and the plane touches the face's wall along the generator, as a plane a hair
    /// off a cylinder's wall does (WR-510).
    #[test]
    fn a_plane_dipped_into_a_cone_past_its_tolerance_crosses_it_instead_of_touching() {
        let k = Kernel::default();
        let mut c = Cone::new_bounded(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            4.0,
            2.0,
            0.0,
            360.0,
            6.0,
            false,
            false,
            false,
        );
        c.make_nurb(&k).unwrap();
        let normal = Vec3::new(3.0, 0.0, 1.0).unitize_or_z();
        let plane_domain = Extent2d::from_bounds(-20.0, -20.0, 20.0, 20.0);
        let cut = |at: Vec3, zone: Option<f64>| {
            let plane = Plane::from_normal(at, normal);
            c.intersect_with_plane_owned(
                &k,
                &axial_domain(&k, &c, 0.0, 6.0),
                &plane,
                PlaneOwner::NoFace,
                &plane_domain,
                Some(1e-7),
                [zone, zone],
            )
            .unwrap()
        };
        let on = Vec3::new(4.0, 0.0, 0.0);
        let dipped = on - 5e-8 * normal;
        let (more, out) = cut(dipped, None);
        assert!(more && out.curves_3d.is_empty(), "{:?}", out.curve_types);
        for (at, zone) in [(on, None), (dipped, Some(1e-7))] {
            let (more, out) = cut(at, zone);
            assert!(!more);
            assert_eq!(out.curve_types, vec![TsectCurveType::Tangent]);
        }
    }

    /// WR-510 (#1525): a plane parallel to a cylinder's axis, turned a hair off its wall,
    /// dips in by 1e-11, far below `tol` = 1e-6, but its two crossing lines each lie
    /// `sqrt(2 R depth)` = 7.7e-6 from the foot, 1.5e-5 apart, so upstream cuts the wall
    /// in two lines. Within a face's zone tolerance (1e-5) it is one tangent line.
    #[test]
    fn issue1525_plane_within_tolerance_of_wall_is_tangent() {
        let k = Kernel::default();
        let mut c = Cone::new_cylinder_bounded(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            3.0,
            0.0,
            360.0,
            12.0,
            false,
            false,
            false,
        );
        c.make_nurb(&k).unwrap();
        let hair = 3.0 - 1e-11;
        let bare = [None, None];
        let zone = Some(1e-5);

        // Bare surfaces keep their two crossing lines.
        let out = wall_section(&k, &c, hair, PlaneOwner::NoFace, bare);
        assert_eq!(out.curve_types, vec![TsectCurveType::Crossing; 2]);

        // A face's zone tolerance, on the plane's face or on the cone's, makes the
        // plane one tangent line on the wall.
        for (owner, zone_tols) in [
            (PlaneOwner::Face(zone), [None, zone]),
            (PlaneOwner::NoFace, [zone, None]),
        ] {
            let out = wall_section(&k, &c, hair, owner, zone_tols);
            assert_eq!(
                out.curve_types,
                vec![TsectCurveType::Tangent],
                "{owner:?} {zone_tols:?}"
            );
            let CurveKind::Line(line) = out.curves_3d[0].kind() else {
                panic!("expected an analytic line");
            };
            let p = line.evaluate_point(line.natural_interval().min());
            assert!((p.x - 3.0).abs() < 1e-9 && p.y.abs() < 1e-9, "{p:?}");
        }

        // Clearly cutting the cylinder: two crossing lines; clearly outside: nothing.
        let out = wall_section(&k, &c, 2.0, PlaneOwner::NoFace, bare);
        assert_eq!(out.curve_types, vec![TsectCurveType::Crossing; 2]);
        assert!(wall_section(&k, &c, 4.0, PlaneOwner::NoFace, bare)
            .curves_3d
            .is_empty());
    }

    /// #31988: a plane leaning 1e-6 rad off the axis of the radius-3 cylinder along z, from 0
    /// to 12, past the parallel test's angle (3.6e-8): x = 3 - dip + 1e-6 z, so it dips `dip`
    /// into the wall at z = 0 and stands `1.2e-5 - dip` off it at z = 12. Its section is an
    /// ellipse of major radius 3 / 1e-6. With the dip and the stand-off both within a face's
    /// zone tolerance (1e-5) the plane holds the generator x = 3 and touches the wall along it:
    /// one tangent line on x = 3, y = 0. Bare surfaces keep the ellipse, and so does a face's
    /// wall the plane dips into by 3e-5, past the zone. A patch of the plane over y = 0.003 to
    /// 0.007 leaves the generator out but holds the ellipse's crossings, from y = 0.006 at
    /// z = 0: those are kept.
    #[test]
    fn a_plane_leaning_a_hair_off_a_cylinders_axis_touches_its_wall_within_the_zone() {
        let k = Kernel::default();
        let mut c = Cone::new_cylinder_bounded(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            3.0,
            0.0,
            360.0,
            12.0,
            false,
            false,
            false,
        );
        c.make_nurb(&k).unwrap();
        let normal = Vec3::new(1.0, 0.0, -1e-6).unitize_or_z();
        let cut_in = |dip: f64, zone: Option<f64>, patch: Option<[f64; 2]>| {
            let origin = Vec3::new(3.0 - dip, 0.0, 0.0);
            let plane = Plane::from_normal(origin, normal);
            let plane_domain = match patch {
                None => Extent2d::from_bounds(-20.0, -20.0, 20.0, 20.0),
                Some([y0, y1]) => {
                    let (u_axis, v_axis) = (plane.position().x_axis(), plane.position().y_axis());
                    let corners = [[y0, 0.0], [y0, 12.0], [y1, 0.0], [y1, 12.0]]
                        .map(|[y, z]| Vec3::new(3.0, y, z) - origin)
                        .map(|d| [d.dot(u_axis), d.dot(v_axis)]);
                    let lo = |i: usize| corners.iter().map(|c| c[i]).fold(f64::INFINITY, f64::min);
                    let hi = |i: usize| {
                        corners
                            .iter()
                            .map(|c| c[i])
                            .fold(f64::NEG_INFINITY, f64::max)
                    };
                    Extent2d::from_bounds(lo(0), lo(1), hi(0), hi(1))
                }
            };
            let (more, out) = c
                .intersect_with_plane_owned(
                    &k,
                    &axial_domain(&k, &c, 0.0, 12.0),
                    &plane,
                    PlaneOwner::NoFace,
                    &plane_domain,
                    None,
                    [zone, zone],
                )
                .unwrap();
            assert!(!more);
            out
        };
        let cut = |dip: f64, zone: Option<f64>| cut_in(dip, zone, None);
        let zone = Some(1e-5);
        let out = cut(6e-6, zone);
        assert_eq!(out.curve_types, vec![TsectCurveType::Tangent]);
        let CurveKind::Line(line) = out.curves_3d[0].kind() else {
            panic!("expected an analytic line");
        };
        let ivl = line.natural_interval();
        for t in [ivl.min(), ivl.max()] {
            let p = line.evaluate_point(t);
            assert!((p.x - 3.0).abs() < 1e-5 && p.y.abs() < 1e-9, "{p:?}");
        }
        for (dip, zone) in [(6e-6, None), (3e-5, zone)] {
            let out = cut(dip, zone);
            assert!(
                !out.curves_3d.is_empty() && !out.curve_types.contains(&TsectCurveType::Tangent),
                "dip {dip} zone {zone:?}: {:?}",
                out.curve_types
            );
        }
        let out = cut_in(6e-6, zone, Some([0.003, 0.007]));
        assert!(
            !out.curves_3d.is_empty() && !out.curve_types.contains(&TsectCurveType::Tangent),
            "patch off the generator: {:?}",
            out.curve_types
        );
    }

    /// The wall face of the radius-3 cylinder along z swept over `start`..`end` degrees.
    fn wall_swept(k: &Kernel, start: f64, end: f64) -> Cone {
        wall_of_radius(k, 3.0, start, end)
    }

    /// [`wall_swept`] for a cylinder of `radius`.
    fn wall_of_radius(k: &Kernel, radius: f64, start: f64, end: f64) -> Cone {
        let mut c = Cone::new_cylinder_bounded(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            radius,
            start,
            end,
            12.0,
            false,
            false,
            false,
        );
        c.make_nurb(k).unwrap();
        c
    }

    /// The kinds of a wall section's curves and where each line starts, as (x, y).
    fn section_lines(out: &SurfaceIntersection) -> Vec<(TsectCurveType, f64, f64)> {
        out.curve_types
            .iter()
            .zip(&out.curves_3d)
            .map(|(kind, curve)| {
                let CurveKind::Line(line) = curve.kind() else {
                    panic!("expected an analytic line");
                };
                let p = line.evaluate_point(line.natural_interval().min());
                (*kind, p.x, p.y)
            })
            .collect()
    }

    /// #20390: a plane a hair inside the wall crosses it in two lines and stays within that
    /// hair of it between them. A face that starts between the tangent line and a crossing
    /// has its own end on the plane by the zone tolerance, and touches the plane along that
    /// end: one tangent line there, not the crossing a little further on (the edge of that
    /// end and the crossing were two lines of one contact, 3.4e-5 apart in the issue's
    /// notch, and the boolean failed between them). All in closed form on the radius-3
    /// wall: the plane `x = 3 - depth` crosses it at `±acos(1 - depth / 3)`.
    #[test]
    fn a_wall_that_starts_between_the_tangent_line_and_a_crossing_touches_along_its_start() {
        let k = Kernel::default();
        let zone = Some(1e-5);
        let faces = [
            (PlaneOwner::Face(zone), [None, zone]),
            (PlaneOwner::NoFace, [zone, None]),
        ];
        let at = |deg: f64| {
            (
                3.0 * det::cos(deg.to_radians()),
                3.0 * det::sin(deg.to_radians()),
            )
        };
        let near = |got: (TsectCurveType, f64, f64), kind: TsectCurveType, (x, y): (f64, f64)| {
            got.0 == kind && (got.1 - x).abs() < 1e-12 && (got.2 - y).abs() < 1e-12
        };

        // the issue's proportions: 1.6e-10 deep (crossings at ±5.9e-4°), the face from
        // 8.6e-5°; and the wall of WR-510's test, 1e-6 deep (±0.0468°), from 0.04°
        for (depth, start) in [(1.6e-10, 8.6e-5), (1e-6, 0.04)] {
            let c = wall_swept(&k, start, 80.0);
            let d = 3.0 - depth;
            let crossing = det::acos(1.0 - depth / 3.0_f64).to_degrees();
            assert!(start < crossing, "{depth}: the face starts on the lens");
            for (owner, zone_tols) in faces {
                let lines = section_lines(&wall_section(&k, &c, d, owner, zone_tols));
                assert_eq!(lines.len(), 1, "{depth} {owner:?}: {lines:?}");
                assert!(
                    near(lines[0], TsectCurveType::Tangent, at(start)),
                    "{depth} {owner:?}: {lines:?}"
                );
            }
            // bare surfaces keep the crossing
            let lines = section_lines(&wall_section(&k, &c, d, PlaneOwner::NoFace, [None; 2]));
            assert_eq!(lines.len(), 1, "{depth}: {lines:?}");
            assert!(
                near(
                    lines[0],
                    TsectCurveType::Crossing,
                    (d, (9.0 - d * d).sqrt())
                ),
                "{depth}: {lines:?}"
            );
        }

        // the mirror image: a face that ends on the lens touches along its end
        let c = wall_swept(&k, -80.0, -0.04);
        for (owner, zone_tols) in faces {
            let lines = section_lines(&wall_section(&k, &c, 3.0 - 1e-6, owner, zone_tols));
            assert_eq!(lines.len(), 1, "{owner:?}: {lines:?}");
            assert!(
                near(lines[0], TsectCurveType::Tangent, at(-0.04)),
                "{owner:?}: {lines:?}"
            );
        }

        // not changed: a face that holds the tangent line touches along it; a face that
        // starts past the crossing meets the plane nowhere; and a plane deeper in the wall
        // than the zone tolerance (1e-4: crossings at ±0.468°) keeps its crossing
        for (owner, zone_tols) in faces {
            let c = wall_swept(&k, -0.01, 80.0);
            let lines = section_lines(&wall_section(&k, &c, 3.0 - 1e-6, owner, zone_tols));
            assert_eq!(lines.len(), 1, "{owner:?}: {lines:?}");
            assert!(
                near(lines[0], TsectCurveType::Tangent, (3.0, 0.0)),
                "{owner:?}: {lines:?}"
            );

            let c = wall_swept(&k, 0.05, 80.0);
            let out = wall_section(&k, &c, 3.0 - 1e-6, owner, zone_tols);
            assert!(out.curves_3d.is_empty(), "{owner:?}");

            let c = wall_swept(&k, 0.3, 80.0);
            let d = 3.0 - 1e-4;
            let lines = section_lines(&wall_section(&k, &c, d, owner, zone_tols));
            assert_eq!(lines.len(), 1, "{owner:?}: {lines:?}");
            assert!(
                near(
                    lines[0],
                    TsectCurveType::Crossing,
                    (d, (9.0 - d * d).sqrt())
                ),
                "{owner:?}: {lines:?}"
            );
        }
    }

    /// The touch along a wall's start is taken only where it is the faces' contact; else
    /// the crossing stays, as before. On the wall of
    /// `a_wall_that_starts_between_the_tangent_line_and_a_crossing_touches_along_its_start`
    /// (from 0.04°, the plane 1e-6 deep, its crossing at 0.0468°, `y = 0.00244949`):
    /// - a requested part of the wall that starts at 0.045°, past the surface's own start
    ///   and before the crossing, does not hold that start, so it is no edge of the face;
    /// - a plane patch from `y = 0.00235` holds the crossing but not the start's line, at
    ///   `y = 3 sin 0.04° = 0.00209440`;
    /// - with a face's zone tolerance grown to 1e-4, a plane 5e-5 deep (its crossing at
    ///   0.3308°) is past the contact tolerance the rim reads, 1e-5, so the wall crosses as
    ///   the rim does; 1e-6 deep it still touches.
    #[test]
    fn the_touch_along_a_walls_start_is_only_the_faces_own_contact() {
        let k = Kernel::default();
        let zone = Some(1e-5);
        let faces = [
            (PlaneOwner::Face(zone), [None, zone]),
            (PlaneOwner::NoFace, [zone, None]),
        ];
        let c = wall_swept(&k, 0.04, 80.0);
        let d: f64 = 3.0 - 1e-6;
        let crossing = (d, (9.0 - d * d).sqrt());
        let whole = axial_domain(&k, &c, 0.0, 12.0);
        let is = |got: &[(TsectCurveType, f64, f64)], kind: TsectCurveType, (x, y): (f64, f64)| {
            got.len() == 1
                && got[0].0 == kind
                && (got[0].1 - x).abs() < 1e-12
                && (got[0].2 - y).abs() < 1e-12
        };
        let start = (
            3.0 * det::cos(0.04_f64.to_radians()),
            3.0 * det::sin(0.04_f64.to_radians()),
        );

        // the requested part of the wall from 0.045°
        let part = Extent2d::from_points(
            c.convert_uv_from_step_to_nurbs(&k, Point2::new(0.045, 0.0))
                .unwrap(),
            c.convert_uv_from_step_to_nurbs(&k, Point2::new(80.0, 12.0))
                .unwrap(),
        );
        for (owner, zone_tols) in faces {
            let lines = section_lines(&wall_section_within(
                &k, &c, d, owner, zone_tols, &part, -20.0,
            ));
            assert!(
                is(&lines, TsectCurveType::Crossing, crossing),
                "{owner:?}: {lines:?}"
            );

            // the plane's patch from y = 0.00235, and one from y = 0.002 that holds the start
            let lines = section_lines(&wall_section_within(
                &k, &c, d, owner, zone_tols, &whole, 0.00235,
            ));
            assert!(
                is(&lines, TsectCurveType::Crossing, crossing),
                "{owner:?}: {lines:?}"
            );
            let lines = section_lines(&wall_section_within(
                &k, &c, d, owner, zone_tols, &whole, 0.002,
            ));
            assert!(
                is(&lines, TsectCurveType::Tangent, start),
                "{owner:?}: {lines:?}"
            );
        }

        // a wall nearly all the way round, from -0.01° to 359.98°, holds the tangent line:
        // the rule's premise fails, whatever the tolerances (here a zone tolerance of 1e-7,
        // under the plane's depth, so the tangent line is not taken either). Its start lies
        // between the tangent line and the crossing at -0.0468°, but that crossing is at
        // the wall's other end; both crossings stay.
        let round = wall_swept(&k, -0.01, 359.98);
        let tight = Some(1e-7);
        let lines = section_lines(&wall_section(
            &k,
            &round,
            d,
            PlaneOwner::NoFace,
            [tight, None],
        ));
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(
            lines
                .iter()
                .all(|l| l.0 == TsectCurveType::Crossing && (l.1 - d).abs() < 1e-12),
            "{lines:?}"
        );
        assert!(
            (lines[0].2 + lines[1].2).abs() < 1e-12
                && (lines[0].2.abs() - crossing.1).abs() < 1e-12,
            "{lines:?}"
        );

        // a wall so small that its whole circle lies within the contact tolerance of the
        // plane (radius 5e-6, the plane through its axis) touches it at no single line: the
        // rim keeps its crossings there, and so does the wall, swept from 10° to 170°, at 90°
        let tiny = wall_of_radius(&k, 5e-6, 10.0, 170.0);
        for (owner, zone_tols) in faces {
            let lines = section_lines(&wall_section(&k, &tiny, 0.0, owner, zone_tols));
            assert!(
                is(&lines, TsectCurveType::Crossing, (0.0, 5e-6)),
                "{owner:?}: {lines:?}"
            );
        }

        // a zone tolerance grown past the contact tolerance
        let grown = Some(1e-4);
        let c = wall_swept(&k, 0.2, 80.0);
        for (owner, zone_tols) in [
            (PlaneOwner::Face(grown), [None, grown]),
            (PlaneOwner::NoFace, [grown, None]),
        ] {
            let d: f64 = 3.0 - 5e-5;
            let lines = section_lines(&wall_section(&k, &c, d, owner, zone_tols));
            assert!(
                is(&lines, TsectCurveType::Crossing, (d, (9.0 - d * d).sqrt())),
                "{owner:?}: {lines:?}"
            );
        }
        let c = wall_swept(&k, 0.04, 80.0);
        for (owner, zone_tols) in [
            (PlaneOwner::Face(grown), [None, grown]),
            (PlaneOwner::NoFace, [grown, None]),
        ] {
            let lines = section_lines(&wall_section(&k, &c, 3.0 - 1e-6, owner, zone_tols));
            assert!(
                is(&lines, TsectCurveType::Tangent, start),
                "{owner:?}: {lines:?}"
            );
        }
    }

    /// WR-510 (#1525): a face swept over 0.04°..0.06° only, cut by the plane `x = 3 - 1e-6`.
    /// The tangent line at 0° is outside the face; the crossing at +0.0468° is inside it,
    /// and bare surfaces keep it. (Where a face's zone tolerance holds the plane in contact
    /// with the wall, the face touches the plane along its start, at 0.04°:
    /// `a_wall_that_starts_between_the_tangent_line_and_a_crossing_touches_along_its_start`.)
    #[test]
    fn issue1525_tangent_line_outside_sweep_keeps_crossing() {
        let k = Kernel::default();
        let mut c = Cone::new_cylinder_bounded(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            3.0,
            0.04,
            0.06,
            12.0,
            false,
            false,
            false,
        );
        c.make_nurb(&k).unwrap();
        let d = 3.0 - 1e-6;
        let out = wall_section(&k, &c, d, PlaneOwner::NoFace, [None, None]);
        assert_eq!(out.curve_types, vec![TsectCurveType::Crossing]);
        let CurveKind::Line(line) = out.curves_3d[0].kind() else {
            panic!("expected an analytic line");
        };
        let p = line.evaluate_point(line.natural_interval().min());
        let y = (3.0 * 3.0 - d * d).sqrt();
        assert!((p.x - d).abs() < 1e-9 && (p.y - y).abs() < 1e-9, "{p:?}");
    }

    #[test]
    fn general_dispatch_preserves_cone_and_all_parameters() {
        let k = Kernel::default();
        let cone = Cone::empty(false);
        let torus = Surface::from(crate::surface::torus::Torus::empty());
        let domain = Extent2d::from_bounds(1.0, 2.0, 3.0, 4.0);
        let other_domain = Extent2d::from_bounds(-1.0, -2.0, 5.0, 6.0);
        // A torus has no case in the native switch: the general intersector gets every
        // parameter unchanged.
        let error = cone.global_surface_intersect_with(&k, &domain,
            IntersectTarget::Surface(&torus), &other_domain, [false, true], Some(0.0123), Some(0.456),
            |request| {
                assert!(core::ptr::eq(request.kernel, &raw const k));
                assert!(core::ptr::eq(request.cone, &raw const cone));
                assert_eq!(*request.domain, domain);
                assert_eq!(*request.other_domain, other_domain);
                assert_eq!(request.use_surface_edges, [false, true]);
                assert_eq!(request.approx_tol_3d, Some(0.0123));
                assert_eq!(request.ang_tol_rad, Some(0.456));
                assert!(matches!(request.other, IntersectTarget::Surface(s) if core::ptr::eq(s, &raw const torus)));
                Err(SolidError::sm_err("test::general_dispatch"))
            }).unwrap_err();
        assert_eq!(error.operation(), "test::general_dispatch");
    }

    #[test]
    fn cylinder_target_reaches_intersect_with_cone() {
        let k = Kernel::default();
        let cone = Cone::empty(false);
        let cylinder = Cone::empty(true);
        let domain = Extent2d::from_bounds(1.0, 2.0, 3.0, 4.0);
        // v1.0.1 SmCone::GlobalSurfaceIntersect (SmCone.cpp:2376-2377) handles
        // SmCylinder_TYPE with SmCone_TYPE in IntersectWithCone; the empty cylinder
        // fails there, before any general fallback.
        let error = cone
            .global_surface_intersect_with(
                &k,
                &domain,
                IntersectTarget::Cone(&cylinder),
                &domain,
                [true, true],
                None,
                None,
                |_| Err(SolidError::sm_err("test::general_dispatch")),
            )
            .unwrap_err();
        assert_ne!(error.operation(), "test::general_dispatch");
    }

    #[test]
    fn identical_object_needs_no_geometry_or_general_fallback() {
        let k = Kernel::default();
        let cone = Cone::empty(false);
        let domain = Extent2d::new();
        let result = cone
            .global_surface_intersect_with(
                &k,
                &domain,
                IntersectTarget::Cone(&cone),
                &domain,
                [true, false],
                None,
                None,
                |_| panic!("same native object must finish before general fallback"),
            )
            .unwrap();
        assert!(result.curves_3d.is_empty());
    }

    #[test]
    fn boundary_dedup_validates_parallel_arrays() {
        let k = Kernel::default();
        let mut valid = SurfaceIntersection::default();
        add(
            &mut valid,
            Curve::from(BSplineCurve::create_degenerate_curve(3, Vec3::ZERO).unwrap()),
            TsectCurveType::Crossing,
        );
        for first in [false, true] {
            for field in 0..4 {
                for count in [0, 2] {
                    let mut malformed = valid.clone();
                    match field {
                        0 => malformed.surface1_uv_curves.resize(count, None),
                        1 => malformed.surface2_uv_curves.resize(count, None),
                        2 => malformed
                            .curve_types
                            .resize(count, TsectCurveType::Crossing),
                        _ => malformed.deviations.resize(count, 0.0),
                    }
                    let (mut out, second) = if first {
                        (malformed, valid.clone())
                    } else {
                        (valid.clone(), malformed)
                    };
                    let error =
                        append_boundary_intersections(&k, &mut out, second, 1e-7).unwrap_err();
                    assert!(
                        error.operation() == OP
                            && error.upstream_status() == Some(crate::error::SM_ERR),
                        "first={first} field={field} count={count}: {error}"
                    );
                    // No removals occurred before the contract failure.
                    assert_eq!(out.curves_3d.len(), 1);
                }
            }
        }
        // Different curve counts between bundles are valid; each bundle only
        // needs its own parallel arrays to agree.
        let mut out = valid;
        append_boundary_intersections(&k, &mut out, SurfaceIntersection::default(), 1e-7).unwrap();
        assert_eq!(out.curves_3d.len(), 1);
        assert_eq!(out.surface1_uv_curves.len(), 1);
        assert_eq!(out.surface2_uv_curves.len(), 1);
        assert_eq!(out.curve_types.len(), 1);
        assert_eq!(out.deviations.len(), 1);
    }

    /// A cone of semi-angle 89.99° against a coaxial cylinder, both far
    /// from the origin. The analytic circle's radial error grows with the slope even
    /// when the axial shift stays inside the tolerance. Either the analytic path
    /// falls back, or the reported deviation stays within the tolerance.
    #[test]
    fn coaxial_steep_coaxial_cone_cylinder_keeps_deviation_within_tol() {
        let k = Kernel::default();
        let slope = det::tan(89.99_f64.to_radians());
        let origin = Vec3::new(1e5, 1e5, 1e5);
        let mut cone = Cone::new_bounded(
            origin,
            Vec3::X,
            Vec3::Y,
            1.0,
            1.0 + 0.01 * slope,
            0.0,
            360.0,
            0.01,
            false,
            false,
            false,
        );
        cone.make_nurb(&k).unwrap();
        let mut cylinder = Cone::new_cylinder_bounded(
            origin,
            Vec3::X,
            Vec3::Y,
            1.0 + 0.005 * slope,
            0.0,
            360.0,
            0.01,
            false,
            false,
            false,
        );
        cylinder.make_nurb(&k).unwrap();
        let domain = cone.rev().base().natural_uv_domain();
        let other = cylinder.rev().base().natural_uv_domain();
        let (more, out) = cone
            .intersect_with_cone(&k, &domain, &cylinder, &other, Some(1e-7))
            .unwrap();
        // Cone against cylinder takes the general intersector, never an analytic circle.
        assert!(
            more,
            "a coaxial cone and cylinder fall back to the general intersector"
        );
        assert!(
            more || (!out.deviations.is_empty() && out.deviations[0] <= 1e-7),
            "more={more} deviations={:?}",
            out.deviations
        );
    }

    /// Two cones meet on a circle of radius 5e-13, above roundoff and
    /// below `EFF_ZERO`. Fall back, or emit a degenerate touching curve. A crossing,
    /// or no curve at all, drops the contact.
    #[test]
    fn coaxial_apex_circle_below_eff_zero_falls_back_or_touches() {
        let k = Kernel::default();
        let mut a = Cone::new_bounded(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            0.0,
            10.0,
            0.0,
            360.0,
            10.0,
            false,
            false,
            false,
        );
        a.make_nurb(&k).unwrap();
        let radius = 5e-13;
        let mut b = Cone::new_bounded(
            Vec3::new(0.0, 0.0, radius),
            Vec3::X,
            Vec3::Y,
            radius,
            20.0 + radius,
            0.0,
            360.0,
            10.0,
            false,
            false,
            false,
        );
        b.make_nurb(&k).unwrap();
        let domain = a.rev().base().natural_uv_domain();
        let other = b.rev().base().natural_uv_domain();
        let (more, out) = a
            .intersect_with_cone(&k, &domain, &b, &other, Some(1e-7))
            .unwrap();
        // Two coaxial cones take the general intersector, never an analytic circle.
        assert!(
            more,
            "two coaxial cones fall back to the general intersector"
        );
        assert!(
            more || (!out.curve_types.is_empty()
                && out
                    .curve_types
                    .iter()
                    .all(|t| *t == TsectCurveType::Touching)),
            "more={more} curve_types={:?}",
            out.curve_types
        );
    }

    /// Two externally tangent cylinders shifted back to the origin from `1e5` keep their
    /// tangent line across the `~5e-12` coordinate quantization rounding when the kernel
    /// records the origin shift scale, while a genuine `1e-7` gap still produces no line.
    #[test]
    fn parallel_tangent_cylinders_keep_line_across_origin_shift_rounding() {
        let k = Kernel::default();
        let make_pin = |origin: Vec3| {
            let mut c = Cone::new_cylinder_bounded(
                origin,
                Vec3::X,
                Vec3::Y,
                0.07,
                0.0,
                360.0,
                0.3,
                false,
                false,
                false,
            );
            c.make_nurb(&k).unwrap();
            c
        };
        let a = make_pin(Vec3::new(0.0, -0.07, -0.14));
        let b_roundoff = make_pin(Vec3::new(0.0, 0.07 + 5e-12, -0.14));
        let b_apart = make_pin(Vec3::new(0.0, 0.07 + 1e-7, -0.14));
        let da = a.rev().base().natural_uv_domain();
        let db_r = b_roundoff.rev().base().natural_uv_domain();
        let db_a = b_apart.rev().base().natural_uv_domain();

        // Without an active origin shift scale, 5e-12 > 2 * EFF_ZERO drops the line.
        let (more0, out0) = a
            .intersect_with_cone(&k, &da, &b_roundoff, &db_r, Some(5e-6))
            .unwrap();
        assert!(!more0);
        assert!(out0.curves_3d.is_empty());

        // With origin_shift_scale = 1e5, the quantization rounding is covered, while 1e-7
        // separation still produces no tangent line.
        k.caches.origin_shift_scale.set(1e5);
        let (more1, out1) = a
            .intersect_with_cone(&k, &da, &b_roundoff, &db_r, Some(5e-6))
            .unwrap();
        assert!(!more1);
        assert_eq!(out1.curves_3d.len(), 1);
        assert_eq!(out1.curve_types, vec![TsectCurveType::Tangent]);

        let (more2, out2) = a
            .intersect_with_cone(&k, &da, &b_apart, &db_a, Some(5e-6))
            .unwrap();
        assert!(!more2);
        assert!(out2.curves_3d.is_empty());
        k.caches.origin_shift_scale.set(0.0);
    }

    /// #33610: the cone from radius 1 at z = 0 to radius 2 at z = 1 (axis z, apex at
    /// z = -1, slope 1) and the plane x = 1, tangent to its narrow rim at (1, 0, 0), meet in
    /// the hyperbola `(1, sinh u, cosh u - 1)` (`section_touching_a_rim`, `a = b = 1`). A
    /// patch of the plane on the outer side of the hyperbola's tangent at `u = 1/2` (its
    /// side along that tangent, the patch on the side away from the branch) meets the
    /// section in that tangent point only: the trim's point piece, a touch. Its interval is
    /// the point curve's `[0, 1]`, inside the hyperbola's `±acosh 2`, so the vertex check
    /// passed it and it was typed a crossing. A patch the branch runs through keeps its arc
    /// as a crossing.
    #[test]
    fn a_rim_section_grazing_a_side_of_the_plane_from_outside_is_a_touch() {
        let k = Kernel::default();
        let mut c = Cone::new_bounded(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            1.0,
            2.0,
            0.0,
            360.0,
            1.0,
            false,
            false,
            false,
        );
        c.make_nurb(&k).unwrap();
        let wall = axial_domain(&k, &c, 0.0, 1.0);
        let zone = Some(1e-5);
        let (sh, ch) = (det::sinh(0.5), det::cosh(0.5));
        let touch = Vec3::new(1.0, sh, ch - 1.0);
        // the plane's u along the tangent there, its v away from the branch's outer side,
        // so its normal is +x
        let n = sqrt(ch * ch + sh * sh);
        let along = Vec3::new(0.0, ch / n, sh / n);
        let toward = Vec3::new(0.0, -sh / n, ch / n);
        let section = |domain: Extent2d| {
            let mut plane = Plane::new(
                touch,
                along,
                toward,
                crate::geom::vector2d::Vec2::new(1.0, 1.0),
                &domain,
            );
            plane.make_nurb().unwrap();
            let (more, out) = c
                .intersect_with_plane_owned(
                    &k,
                    &wall,
                    &plane,
                    PlaneOwner::Face(zone),
                    &domain,
                    None,
                    [None, zone],
                )
                .unwrap();
            assert!(!more);
            out
        };

        // the patch below the tangent: one touch at the tangent point
        let out = section(Extent2d::from_bounds(-1.0, -1.0, 1.0, 0.0));
        assert_eq!(out.curves_3d.len(), 1, "{:?}", out.curve_types);
        assert_eq!(out.curve_types, [TsectCurveType::Touching]);
        let point = &out.curves_3d[0];
        assert!(point.is_degenerate(&k, EFF_ZERO, None).unwrap());
        let ivl = point.natural_interval();
        let p = point.evaluate_point(&k, ivl.mid()).unwrap();
        // A graze is a double root: the trim's tolerance (`EFF_ZERO_SQRT`, no approximation
        // tolerance given) holds the point within it of the side, and so along the side
        // within `sqrt(2 R tol)` of the tangent point, `R = (sh^2 + ch^2)^(3/2)` the radius
        // of curvature there. On the hyperbola: `x = 1`, `(1 + z)^2 - y^2 = 1`.
        let tol = EFF_ZERO_SQRT;
        let radius = n * n * n;
        assert!((p - touch).dot(toward).abs() <= tol, "{p:?}");
        assert!(p.distance(touch) <= sqrt(2.0 * radius * tol), "{p:?}");
        assert!((p.x - 1.0).abs() < 1e-12, "{p:?}");
        assert!(
            ((1.0 + p.z) * (1.0 + p.z) - p.y * p.y - 1.0).abs() < 1e-9,
            "{p:?}"
        );

        // the patch across the tangent: the hyperbola's arc through it, a crossing
        let out = section(Extent2d::from_bounds(-1.0, -1.0, 1.0, 0.1));
        assert!(!out.curves_3d.is_empty());
        for (curve, kind) in out.curves_3d.iter().zip(&out.curve_types) {
            assert!(!curve.is_degenerate(&k, EFF_ZERO, None).unwrap());
            assert_eq!(*kind, TsectCurveType::Crossing);
        }
    }

    /// #36333 with #33610: the cone of the test above and the plane `x = 1 - 2.4e-10`, a hair
    /// inside its narrow rim, the plane's patch with a side along `z = 0` through the touch
    /// `F = (1 - 2.4e-10, 0, 0)`: the section is the hyperbola
    /// `d (sinh u, (cosh u - 1) / (2 - d))`, `d = 1 - 2.4e-10`, of the cone narrowed to `d` at
    /// that rim, tangent to that side at `F`. The patch
    /// below the side is grazed from outside there: one touch at `F`, not one from each half
    /// of the branch. A patch above holds the branch, or its part between two sides across
    /// the rim: two crossings that meet at `F`, or one that ends there where a corner of the
    /// patch is `F`. A patch that runs on past the rim keeps the exact section, one crossing.
    #[test]
    fn a_rim_section_a_hair_inside_grazing_a_side_from_outside_is_one_touch() {
        let k = Kernel::default();
        let mut c = Cone::new_bounded(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            1.0,
            2.0,
            0.0,
            360.0,
            1.0,
            false,
            false,
            false,
        );
        c.make_nurb(&k).unwrap();
        let wall = axial_domain(&k, &c, 0.0, 1.0);
        let zone = Some(1e-5);
        let touch = Vec3::new(1.0 - 2.4e-10, 0.0, 0.0);
        let section = |y: (f64, f64), z: (f64, f64)| {
            let domain = Extent2d::from_bounds(y.0, z.0, y.1, z.1);
            let mut plane = Plane::new(
                touch,
                Vec3::Y,
                Vec3::Z,
                crate::geom::vector2d::Vec2::new(1.0, 1.0),
                &domain,
            );
            plane.make_nurb().unwrap();
            let (more, out) = c
                .intersect_with_plane_owned(
                    &k,
                    &wall,
                    &plane,
                    PlaneOwner::Face(zone),
                    &domain,
                    None,
                    [None, zone],
                )
                .unwrap();
            assert!(!more);
            out
        };
        // How far a point may stand from `F`: the trim's tolerance across the side and, the
        // graze a double root, `sqrt(2 R tol)` along it, `R = d^2 / d < 1` at the vertex.
        let near = sqrt(2.0 * EFF_ZERO_SQRT);

        let out = section((-2.0, 2.0), (-1.0, 0.0));
        assert_eq!(out.curve_types, [TsectCurveType::Touching]);
        assert_eq!(out.curves_3d.len(), 1);
        let point = &out.curves_3d[0];
        assert!(point.is_degenerate(&k, EFF_ZERO, None).unwrap());
        let p = point
            .evaluate_point(&k, point.natural_interval().mid())
            .unwrap();
        assert!(p.distance(touch) <= near, "{p:?}");

        // (the far ends: at the wall's far rim, `y = +-sqrt(4 - d^2)`, or on the patch's
        // sides across the rim, which lie unevenly about the touch)
        let far = sqrt(3.0);
        for (y, want) in [
            ((-2.0, 2.0), vec![-far, far]),
            ((-2.0, 0.5), vec![-far, 0.5]),
            ((-0.7, 0.5), vec![-0.7, 0.5]),
            ((0.0, 0.5), vec![0.5]),
            ((-0.7, 0.0), vec![-0.7]),
        ] {
            let out = section(y, (0.0, 1.5));
            assert_eq!(out.curve_types, vec![TsectCurveType::Crossing; want.len()]);
            // the narrowed cone's section says how far it lies from this cone, and does
            let lens = 1.0 - touch.x;
            assert_eq!(out.deviations.len(), want.len());
            for d in &out.deviations {
                assert!((lens..lens + 1e-13).contains(d), "{y:?}: {d} for {lens}");
            }
            for curve in &out.curves_3d {
                let ivl = curve.natural_interval();
                for i in 0..=20 {
                    let t = ivl.min() + f64::from(i) / 20.0 * (ivl.max() - ivl.min());
                    let p = curve.evaluate_point(&k, t).unwrap();
                    let gap = (det::hypot(p.x, p.y) - (1.0 + p.z)).abs();
                    assert!(gap <= out.deviations[0], "{y:?}: {p:?} is {gap} off");
                }
            }
            let mut far_ends = Vec::new();
            for curve in &out.curves_3d {
                assert!(!curve.is_degenerate(&k, EFF_ZERO, None).unwrap());
                let ivl = curve.natural_interval();
                let ends = [ivl.min(), ivl.max()].map(|t| curve.evaluate_point(&k, t).unwrap());
                let at_touch = ends.iter().filter(|p| p.distance(touch) < 1e-9).count();
                assert_eq!(at_touch, 1, "{y:?}: {ends:?}");
                far_ends.extend(ends.iter().map(|p| p.y).filter(|y| y.abs() > 1e-9));
            }
            // (the wall's far rim itself, the point an edge of the plane's face meets it at)
            for curve in &out.curves_3d {
                let ivl = curve.natural_interval();
                for t in [ivl.min(), ivl.max()] {
                    let p = curve.evaluate_point(&k, t).unwrap();
                    if p.z > 0.9 {
                        assert!((p.z - 1.0).abs() < 1e-13, "{p:?}");
                        assert!((det::hypot(p.x, p.y) - 2.0).abs() < 1e-13, "{p:?}");
                    }
                }
            }
            far_ends.sort_by(f64::total_cmp);
            assert_eq!(far_ends.len(), want.len(), "{y:?}: {far_ends:?}");
            for (got, want) in far_ends.iter().zip(&want) {
                assert!((got - want).abs() < 1e-7, "{y:?}: {far_ends:?}");
            }
        }

        let out = section((-2.0, 2.0), (-1.0, 1.5));
        assert_eq!(out.curve_types, [TsectCurveType::Crossing]);
    }

    /// The wall `r = 1 + z` over `z` in 0..1 swept `sweep_deg` from `start_deg`, cut by the
    /// plane `x = 1 + gap` as two faces are; the plane's patch ends at the rim's plane
    /// `z = 0` (#37653).
    fn section_beside_the_rim(
        k: &Kernel,
        gap: f64,
        sweep: [f64; 2],
        approx_tol: Option<f64>,
    ) -> (bool, SurfaceIntersection) {
        let mut c = Cone::new_bounded(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            1.0,
            2.0,
            sweep[0],
            sweep[1],
            1.0,
            false,
            false,
            false,
        );
        c.make_nurb(k).unwrap();
        let wall = axial_domain(k, &c, 0.0, 1.0);
        let domain = Extent2d::from_bounds(-2.0, 0.0, 2.0, 1.5);
        let mut plane = Plane::new(
            Vec3::new(1.0 + gap, 0.0, 0.0),
            Vec3::Y,
            Vec3::Z,
            crate::geom::vector2d::Vec2::new(1.0, 1.0),
            &domain,
        );
        plane.make_nurb().unwrap();
        let zone = Some(1e-5);
        c.intersect_with_plane_owned(
            k,
            &wall,
            &plane,
            PlaneOwner::Face(zone),
            &domain,
            approx_tol,
            [zone, zone],
        )
        .unwrap()
    }

    /// At unit radius the round-off bound is gamma(32) times the frame size plus
    /// the far radius. A 6e-15 gap is inside it; a 3e-8 gap is far outside it. The
    /// first must use the general intersector exactly as the original touch branch
    /// does, even when the second construction is selected.
    #[test]
    fn a_rim_gap_within_rounding_keeps_the_original_section_branch() {
        let mut k = Kernel::default();
        for enabled in [false, true] {
            let ((more, _), _) = k.with_near_touches(enabled, |k| {
                section_beside_the_rim(k, 6e-15, [0.0, 360.0], None)
            });
            assert!(more, "rounding gap, enabled {enabled}");
        }
        let ((main, _), met) = k.with_near_touches(false, |k| {
            section_beside_the_rim(k, 3e-8, [0.0, 360.0], None)
        });
        assert!(main);
        assert!(met);
        let ((near, _), _) = k.with_near_touches(true, |k| {
            section_beside_the_rim(k, 3e-8, [0.0, 360.0], None)
        });
        assert!(!near);
    }

    /// #37653: a plane a hair outside the rim meets the wall in one whole branch of
    /// `(1 + z)^2 - y^2 = (1 + gap)^2`, its vertex `(1 + gap, 0, gap)` on the wall and
    /// never midway between the rim and the patch's side. Farther out, or with the wall
    /// coming back past its sweep's gap (270 degrees and more, reach `acos(1/2) = 60`
    /// degrees), the general intersector keeps the section.
    #[test]
    fn a_plane_a_hair_outside_the_rim_cuts_one_exact_branch() {
        let k = Kernel::default();
        for approx_tol in [None, Some(5e-6)] {
            for gap in [1e-9, 1.25e-6, 4.25e-6, 1.05e-5, 1.9e-5] {
                let (more, out) = section_beside_the_rim(&k, gap, [0.0, 360.0], approx_tol);
                assert!(!more, "gap {gap}");
                assert_eq!(out.curve_types, [TsectCurveType::Crossing], "gap {gap}");
                assert_eq!(out.curves_3d.len(), 1, "gap {gap}");
                let curve = &out.curves_3d[0];
                let ivl = curve.natural_interval();
                let d = 1.0 + gap;
                for i in 0..=64 {
                    let t = ivl.min() + ivl.length() * f64::from(i) / 64.0;
                    let p = curve.evaluate_point(&k, t).unwrap();
                    assert!((p.x - d).abs() < 1e-12, "gap {gap}: {p:?}");
                    let off = (1.0 + p.z) * (1.0 + p.z) - p.y * p.y - d * d;
                    assert!(off.abs() < 1e-11, "gap {gap}: {p:?}");
                    assert!(p.z > gap - 1e-12, "gap {gap}: {p:?}");
                }
                let vertex = curve.evaluate_point(&k, ivl.mid()).unwrap();
                assert!(
                    vertex.distance(Vec3::new(d, 0.0, gap)) < 1e-9,
                    "gap {gap}: {vertex:?}"
                );
                // both ends on the wall's far rim, `z = 1`, `r = 2`
                let half = sqrt(4.0 - d * d);
                let mut ends = [ivl.min(), ivl.max()].map(|t| curve.evaluate_point(&k, t).unwrap());
                ends.sort_by(|p, q| p.y.total_cmp(&q.y));
                for (p, y) in ends.into_iter().zip([-half, half]) {
                    assert!(p.distance(Vec3::new(d, y, 1.0)) < 1e-9, "gap {gap}: {p:?}");
                }
            }
            let (more, _) = section_beside_the_rim(&k, 1e-3, [0.0, 360.0], approx_tol);
            assert!(more, "a plane well outside the rim");
            // the wall from 30 degrees round to 10: the touch at 0 (360) is on it, and so
            // are both sides of the gap from 10 to 30
            let (more, _) = section_beside_the_rim(&k, 4.25e-6, [30.0, 370.0], approx_tol);
            assert!(more, "a wall that comes back past its gap");
        }
    }
}
