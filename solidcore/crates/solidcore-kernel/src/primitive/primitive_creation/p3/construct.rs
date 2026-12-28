//! Curve-sweep, swung, skinned and blended primitive orchestration.
//!
//! Upstream: `source/SMLib/src/SmPrimitiveCreation.cpp`,
//! `source/SMLib/src/SmBSplineSurfaceNLib.cpp` (`CreateSwungSurface`).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`PrimitiveCreation::create_curve_sweep`] | `CreateCurveSweep` |
//! | [`PrimitiveCreation::create_curve_sweep_with_placements`], `profile_motions` (private) | `CreateCurveSweep` with the SolidCraft fork's `pOptPlacements` |
//! | [`PrimitiveCreation::create_swung_primitive`] | `CreateSwungPrimitive` |
//! | [`PrimitiveCreation::create_skin_from_faces`] | `CreateSkinFromFaces` |
//! | [`PrimitiveCreation::create_blend_primitive`] | `CreateBlendPrimitive` |
//! | `swung_curve_scale` (private) | `CreateSwungPrimitive` scale initialization |
//! | `swung_surface` (private) | `CreateSwungSurface` virtual NURB acquisition |
//!
//! Deviations: typed service resolution replaces pointers. Output face lists
//! preserve partial results; owned geometry handles cleanup. Missing analytic
//! NURBs are generated on owned copies with caller context/owner. No recursion.
//! Not upstream (WR-404, tangency-labs/solidcore#411): the curve sweep's caps
//! come from the side faces at the sweep's ends (`sweep_end_curves`), not the first
//! and last `count` side faces.
//! Not upstream (T-2272): the curve sweep joins each run of a profile's consecutive
//! collinear lines into one line before joining the profile (`join_collinear_lines`), so
//! the face swept from the run has one knot span across it, not one per line with the
//! parameter speed jumping between them.
//! Not upstream (#24492): a sweep's path has its runs of consecutive collinear lines joined
//! the same way before it is joined into one curve ([`join_collinear_path_lines`]).
//! Not upstream (tangency-labs/solidcore#2192, WR-675): a sweep along a closed path
//! whose end sections lie on its start sections (`sweep_ends_coincide`) is not capped,
//! so the stitch joins its side faces' end edges to their start edges.
//! Not upstream: an exact path sweep whose face boundary is only approximately
//! singular refuses, and the closed path is built piece by piece at the true offset.
//! Not upstream (the SolidCraft fork's tangency-labs/smlib 5d3939e, WR-523, #1450):
//! [`PrimitiveCreation::create_curve_sweep_with_placements`] reports the rigid motions
//! carrying the profile onto the first, middle and last sections.
//! Not upstream: [`PrimitiveCreation::create_skin_from_faces`] skins sections on
//! parallel planes at their planes' distances (`SectionPlanes`) where the chord-length
//! skin's control points leave the slab between the first and last planes and the
//! plane-distance skin bounds the departure more tightly. Subdivision can prove the
//! plane-distance skin stays in the slab and reaches less far than a chord-length skin
//! that actually leaves it, even when the unrefined control nets suggest otherwise. Where the
//! plane-distance skin is not taken and the ends are free, the chord-length nets decide
//! (SolidCraft #15863): the end caps whose planes an interior control row goes behind are the
//! ends that leave toward their neighbouring sections (`skinned_surface_with_chord_ends`), and
//! that skin is built, or the loft fails with its cause: upstream's chord-length skin dips
//! behind its end plane there and crosses its own cap.
//! Not upstream (#15263): turning planar sections carry their winding along the
//! centroid travel and align their cyclic seams by exact curve evaluations before
//! joining. Parallel sections with coherent winding retain their correspondence.
//! Not upstream: [`PrimitiveCreation::create_skin_from_faces_traced`] takes how the skin
//! leaves its end sections ([`SkinEnd`]); a free end is the skin as it always was, a square
//! one is skinned by [`crate::sweep::skin_ends`], and a leave (an angle and a strength against
//! the free skin) conditions both ends of the free skin as built, its parameters included
//! (`skinned_surface_leaving`).
//! Not upstream (#11759): a layer's skin whose control lines across the sections turn back
//! on themselves (the chord-length parameters follow sections that widen by a jump), or
//! whose interior control rows along the sections do (sections of crossing shapes, an
//! upright ellipse beside a flat slot, tangency-labs/solidcore#3457), gets knots across the
//! sections (`refined_across_sections`), so the check accepts its net; the surface is
//! unchanged, and a skin whose net does not turn back is built as before.
//! **Statuses pass on** (WR-662; SolidCraft change, tangency-labs/smlib c8f6a31): the
//! statuses upstream drops here are returned (`SER`).

use super::{
    geometry::{prepare_curve_sweep, GeometryHandle, PreparedCurveSweep},
    PrimitiveAccess,
};
use crate::blend::fillet_section::interval::Ivl;
use crate::curve::composite_curve::CompositeCurve;
use crate::curve::curve::p2::CurvePropertyType;
use crate::curve::curve::p7::PropertyAnalysisOptions;
use crate::curve::curve::Curve;
use crate::error::primitive::PrimitiveFailure;
use crate::error::sweep::SweepFailure;
use crate::error::{ignore_status, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::ZONE_TOL_3D;
use crate::geom::vector2d::Point2;
use crate::math::{Point3, Vec3, EFF_ZERO_DEG, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_curve::p1::BSplineCurve;
use crate::nurbs::b_spline_surface::p1::{BSplineSurface, SurfParamType};
use crate::nurbs::b_spline_surface_n_lib::p2::SkinnedSurfaceOptions;
use crate::nurbs::knots::Side;
use crate::offset::construction::sheets::{certify_regular, Regularity};
use crate::primitive::primitive_creation::{p1::PrimitiveCreation, SweepOptions};
use crate::surface::procedural_sweep::ProceduralSweep;
use crate::surface::surface::assert_valid::{
    fails_net_fold_test, grid_has_non_monotonic_points_to_rounding,
};
use crate::surface::surface::{
    p2::{BlendEndType, CurvatureType, DerivSurfDefinition},
    Surface,
};
use crate::sweep::ring_walls::{ring_walls, RingWalls};
use crate::sweep::skin_closed::{
    skinned_surface_closed, skinned_surface_closed_again, CLOSED_SKIN_FEWEST_SECTIONS,
};
use crate::sweep::skin_ends::{
    end_tangents_of, leave_regular, leaves_of, open_end_tangents, skinned_surface_leaving,
    skinned_surface_with_chord_ends, skinned_surface_with_end_tangents, SkinEnd, SkinStarts,
};
use crate::sweep::skin_through_stack::{
    skinned_surfaces_through_stack, stack_skin_is_wrong, stack_skins_cross, LoftWalls,
    LoftWallsFound, MappedSkin, Stack, WALLS_CROSS,
};
use crate::sweep::topology_sweep::access::{FaceRef, RegionRef};
use crate::topology::{Brep, BrepId, EdgeuseId, FaceId};

use super::skin_sources::{layer_sources, LoopSpans, NotTraced, Segment, SkinSources, SkinTrace};

const OP: &str = "primitive::primitive_creation::p3";

/// Exact polygon area moments for degree-one profile curves. A whole polygon may
/// be one B-spline edge: its control points are exact corners, not display vertices.
fn linear_section_centroid(
    loops: &[(CompositeCurve, Vec<crate::topology::EdgeId>)],
    normal: Vec3,
) -> Result<Option<Point3>> {
    let mut origin = None;
    let mut twice_area = 0.0;
    let mut moment = Vec3::ZERO;
    for (composite, _) in loops {
        let curve = composite.clone().make_composite_nurb()?;
        if curve.degree()? != 1 {
            return Ok(None);
        }
        let points = curve.control_points()?;
        let Some((first, last)) = points.first().zip(points.last()) else {
            return Ok(None);
        };
        let first = first.to_euclid();
        if first != last.to_euclid() {
            return Ok(None);
        }
        let reference = *origin.get_or_insert(first);
        for pair in points.windows(2) {
            let Some((p, q)) = pair.first().zip(pair.get(1)) else {
                continue;
            };
            let p = p.to_euclid() - reference;
            let q = q.to_euclid() - reference;
            let area = p.cross(q).dot(normal);
            twice_area += area;
            moment += (p + q) * area;
        }
    }
    let Some(origin) = origin else {
        return Ok(None);
    };
    if !twice_area.is_finite() || twice_area == 0.0 {
        return Ok(None);
    }
    let centroid = origin + moment / (3.0 * twice_area);
    if ![centroid.x, centroid.y, centroid.z]
        .iter()
        .all(|v| v.is_finite())
    {
        return Err(SolidError::primitive(
            OP,
            PrimitiveFailure::SectionNotFinite,
        ));
    }
    Ok(Some(centroid))
}

/// The share of a curved section's size its centroid's enclosure is narrowed to
/// ([`curved_section_centroid`]): the skin takes only sides of planes from the centroid, and
/// a side the enclosure leaves open is decided on the integrated centroids instead.
const CENTROID_SHARE: f64 = 1e-4;

/// Not upstream: the centroid of a planar section whose loops are curved (any degree, rational
/// or not), from the certified enclosure of its area and first moments
/// ([`crate::mass::loop_moments::projected_centroid`]: Green's theorem over each loop's joined
/// B-spline, Taylor models on its knot spans, rounding counted) seen along the axis its normal is
/// nearest, narrowed to [`CENTROID_SHARE`] of the section's size each way, and carried back onto
/// the section's plane through the first loop's start (a parallel projection keeps the
/// centroid), with the distance from it the centroid lies within. The skin takes only sides of
/// the sections' planes from it, each decided only where that distance leaves no doubt
/// (`create_skin_from_faces_traced`); integrating the face took a millisecond and more per
/// section of arcs. `None` for a loop that does not close, a section of no area, or an
/// enclosure that does not narrow that far within its budget: the face is then integrated.
fn curved_section_centroid(
    k: &crate::kernel::Kernel,
    loops: &[(CompositeCurve, Vec<crate::topology::EdgeId>)],
    normal: Vec3,
) -> Result<Option<(Point3, f64)>> {
    use crate::blend::fillet_section::certificate::NurbsCurve;
    use crate::mass::loop_moments::{projected_centroid, CoordinatePlane, LoopPiece};

    let n = [normal.x, normal.y, normal.z];
    let Some(plane) = CoordinatePlane::facing(n) else {
        return Ok(None);
    };
    let mut curves = Vec::new();
    let mut start: Option<Point3> = None;
    let (mut lo, mut hi) = (
        Point3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY),
        Point3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
    );
    for (composite, _) in loops {
        let curve = composite.clone().make_composite_nurb()?;
        let domain = curve.natural_interval();
        let first = curve.evaluate_point(domain.min())?;
        let last = curve.evaluate_point(domain.max())?;
        let size = 1.0 + first.length();
        if (first - last).length() > EFF_ZERO_SQRT * size {
            return Ok(None);
        }
        start.get_or_insert(first);
        let (points, _) = curve.control_polygon()?;
        for p in points {
            lo = Point3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
            hi = Point3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
        }
        let Ok(cn) = NurbsCurve::of(&curve) else {
            return Ok(None);
        };
        curves.push((cn, [domain.min(), domain.max()]));
    }
    let Some(start) = start else {
        return Ok(None);
    };
    let size = (hi - lo).length();
    if !(size.is_finite() && size > 0.0) {
        return Ok(None);
    }
    let pieces: Vec<Vec<LoopPiece<'_>>> = curves
        .iter()
        .map(|(curve, range)| {
            vec![LoopPiece {
                curve,
                forwards: true,
                range: *range,
            }]
        })
        .collect();
    let Some(([cx, cy], radius)) = projected_centroid(k, &pieces, plane, CENTROID_SHARE * size)?
    else {
        return Ok(None);
    };
    // the third coordinate from the plane through the first loop's start
    let ([sx, sy], sz) = plane.split([start.x, start.y, start.z]);
    let ([nx, ny], nz) = plane.split(n);
    let cz = sz - (nx * (cx - sx) + ny * (cy - sy)) / nz;
    let [x, y, z] = plane.place([cx, cy], cz);
    let centroid = Point3::new(x, y, z);
    // the lifted coordinate moves by at most twice as much (|n_x|, |n_y| <= |n_z|): within
    // three times the plane's distance in all, the lift's rounding with it
    let radius = 3.0 * radius + 4.0 * f64::EPSILON * (x.abs() + y.abs() + z.abs());
    Ok(
        ([x, y, z].iter().all(|v| v.is_finite()) && radius.is_finite())
            .then_some((centroid, radius)),
    )
}

/// The centroid of section `face` by integrating the face, as upstream takes it.
fn integrated_centroid(a: &mut impl PrimitiveAccess, face: FaceRef) -> Result<Point3> {
    Ok(a.with_primitive_brep(face.0, |k, b| {
        // Integration accuracy is independent of the skin's zero
        // approximation tolerance for exact section interpolation.
        crate::mass::integrator::properties::face_centroid(k, b, face.1, 1e-9)
    })?
    .1)
}

/// Whether a section faces back from the one before it (not upstream): the step between them
/// leaves the one, `before` over its plane, and arrives at the other, `after` over its plane, on
/// opposite sides. A plane the step lies in to `within` faces neither way.
fn faces_back(before: f64, after: f64, within: f64) -> bool {
    (before < -within && after > within) || (before > within && after < -within)
}

/// How near a section's plane the end of a closed skin's `step` counts as in it (not upstream):
/// the B-rep's `tolerance`, or [`EFF_ZERO_DEG`] over the step's length.
fn facing_within(tolerance: f64, step: Vec3) -> f64 {
    tolerance.max(step.length() * EFF_ZERO_DEG.to_radians())
}

/// The normal of section `face`'s surface at the middle of its box.
fn section_normal(a: &impl PrimitiveAccess, brep: BrepId, face: FaceRef) -> Result<Vec3> {
    let domain = crate::topology::face::p2::uv_domain(a.brep(face.0)?, face.1)?;
    section_surface(a, face)?.evaluate_normal(
        a.kernel(brep)?,
        domain.evaluate(0.5, 0.5),
        Side::Left,
        Side::Left,
    )
}

/// The section of a closed skin its sections are wound and started from, each by the one before
/// it (not upstream, #34056): the one after the last step that lies in the plane of a section it
/// joins ([`facing_within`]). Such a step (across a half ring, whose two ends share a plane) says
/// nothing of which way a section faces. Followed last, as the step that closes the chain, it is
/// not asked, and the loft is the same whichever section is given first. 0, the first given,
/// where every step tells, where the closing step already is such a one, and for sections not
/// all planar.
fn closed_chain_start(
    a: &mut impl PrimitiveAccess,
    brep: BrepId,
    faces: &[FaceRef],
) -> Result<usize> {
    let mut planes = Vec::new();
    for &face in faces {
        let surface = section_surface(a, face)?;
        if !matches!(
            surface.kind(),
            crate::surface::surface::SurfaceKind::Plane(_)
        ) {
            return Ok(0);
        }
        let normal = section_normal(a, brep, face)?;
        planes.push((integrated_centroid(a, face)?, normal));
    }
    let tolerance = a.brep(brep)?.tolerance();
    let silent = |from: &(Point3, Vec3), to: &(Point3, Vec3)| {
        let step = to.0 - from.0;
        let within = facing_within(tolerance, step);
        from.1.dot(step).abs() <= within || to.1.dot(step).abs() <= within
    };
    if let (Some(first), Some(last)) = (planes.first(), planes.last()) {
        if silent(last, first) {
            return Ok(0);
        }
    }
    let mut start = 0;
    for (i, (from, to)) in planes.iter().zip(planes.iter().skip(1)).enumerate() {
        if silent(from, to) {
            start = i + 1;
        }
    }
    Ok(start)
}

/// `items` with the first `by` of them moved to the end, in order.
fn moved_round<T>(items: Vec<T>, by: usize) -> Vec<T> {
    let mut rest = items.into_iter();
    let head: Vec<T> = rest.by_ref().take(by).collect();
    rest.chain(head).collect()
}

/// The centre of a loop that is one full circle (one segment, a circle of a whole turn); `None`
/// for any other loop.
fn loop_circle_centre(composite: &CompositeCurve) -> Option<Point3> {
    let [segment] = composite.segments() else {
        return None;
    };
    let crate::curve::curve::CurveKind::Ellipse(e) = segment.curve.kind() else {
        return None;
    };
    let turn = e.step_interval();
    (e.is_circle() && (turn.max() - turn.min() - 360.0).abs() < 1e-9).then(|| e.position().origin())
}

/// The loop `composite`, one full circle about `centre`, turned about its own axis so that it
/// starts at the angle of `target` (not upstream): the same circle, its curve the same but for
/// where it starts, so its parameterisation keeps its shape and the skin's rulings between it
/// and the circle before stay straight. `None` where it starts there already, to `tol` along
/// the circle.
///
/// # Errors
///
/// Those of the join, the evaluation, the copy and the move.
fn circle_turned_to(
    k: &crate::kernel::Kernel,
    composite: &CompositeCurve,
    centre: Point3,
    target: Point3,
    tol: f64,
) -> Result<Option<CompositeCurve>> {
    let [segment] = composite.segments() else {
        return Ok(None);
    };
    let crate::curve::curve::CurveKind::Ellipse(e) = segment.curve.kind() else {
        return Ok(None);
    };
    let axis = e.position().z_axis();
    let radius = e.x_radius().abs();
    let joined = composite.clone().make_composite_nurb()?;
    let start = joined.evaluate_point(joined.natural_interval().min())?;
    let flat = |v: Vec3| v - axis * axis.dot(v);
    let (u, w) = (flat(start - centre), flat(target - centre));
    let angle = crate::math::det::atan2(axis.dot(u.cross(w)), u.dot(w));
    // (a NaN angle keeps the loop as it is)
    if angle.is_nan() || angle.abs() * radius <= tol {
        return Ok(None);
    }
    let mut turn = Axis2Placement::IDENTITY;
    turn.rotate_about_axis_at_point(angle, centre, axis);
    let mut curve = segment.curve.copy(k)?;
    curve.transform(k, &turn, None)?;
    let mut turned = composite.clone();
    let mut moved = segment.clone();
    moved.curve = curve;
    turned.set_segment(0, moved)?;
    Ok(Some(turned))
}

/// The move that lays one section over the next (not upstream, #34056): the middle and the normal
/// `from` onto `to`, turned no more than the two planes are. Planes turned right over have no
/// common line to turn about: theirs is square to the step between the middles.
fn section_onto(from: (Point3, Vec3), to: (Point3, Vec3)) -> Axis2Placement {
    let step = to.0 - from.0;
    let across = from.1.cross(to.1);
    let along = from.1.dot(to.1);
    let over = along < 0.0 && from.1.is_parallel_to(to.1, EFF_ZERO_DEG);
    let axis = if over { from.1.cross(step) } else { across };
    let mut onto = Axis2Placement::IDENTITY;
    let angle = crate::math::det::atan2(across.length(), along);
    onto.rotate_about_axis_at_point(angle, from.0, axis);
    onto.translate(step);
    onto
}

/// Carry the winding through a turn before joining the section's constituent curves.
/// Reorder the edge provenance with the curves, so skin history follows the new seam.
///
/// The section starts where it lies nearest `previous`: as the two lie in space or, with `onto`
/// (not upstream, #34056), as they lie once `previous` is moved by it ([`section_onto`]). In space
/// the inner side of a section is nearer to every point of one turned from it than that point's own
/// counterpart is, so a section whose outer side has as much of the loop's range as its inner
/// side (a half disc on a block, a third of a turn on) could be started half a loop away.
fn align_section_loop(
    k: &crate::kernel::Kernel,
    composite: &mut CompositeCurve,
    edges: &mut Vec<crate::topology::EdgeId>,
    previous: &BSplineCurve,
    onto: Option<&Axis2Placement>,
    reverse: bool,
) -> Result<()> {
    // A closed B-spline can hold an entire loop in one edge. Its knot parameters
    // are seam candidates too; every piece retains that edge's source.
    if composite.num_segments() == 1 {
        let joined = composite.make_composite_nurb()?;
        let domain = joined.natural_interval();
        let (knots, _) = joined.knots(None)?;
        let mut remainder = Curve::from(joined);
        let mut pieces = Vec::new();
        for t in knots {
            if t > domain.min() && t < domain.max() {
                let interval = remainder.natural_interval();
                let mut head = remainder.copy(k)?;
                // These are existing exact knots. Trim directly rather than using
                // SplitCurve's proximity rejection for arbitrary split parameters.
                head.trim(
                    k,
                    &mut crate::geom::extent1d::Extent1d::from_min_max(interval.min(), t),
                    crate::nurbs::b_spline_curve_n_lib::TrimMode::Notify,
                )?;
                remainder.trim(
                    k,
                    &mut crate::geom::extent1d::Extent1d::from_min_max(t, interval.max()),
                    crate::nurbs::b_spline_curve_n_lib::TrimMode::Notify,
                )?;
                pieces.push(head);
            }
        }
        if !pieces.is_empty() {
            pieces.push(remainder);
            for piece in &mut pieces {
                let interval = piece.natural_interval();
                piece.edit_parameterization(
                    k,
                    &crate::geom::extent1d::Extent1d::from_min_max(
                        domain.min(),
                        domain.min() + interval.max() - interval.min(),
                    ),
                )?;
            }
            if let Some(&edge) = edges.first() {
                edges.resize(pieces.len(), edge);
            }
            *composite = CompositeCurve::with_curves(3, pieces, true, None, None)?;
        }
    }
    let mut segments = composite.segments().to_vec();
    if reverse {
        segments.reverse();
        edges.reverse();
        for segment in &mut segments {
            segment.same_sense = !segment.same_sense;
            std::mem::swap(&mut segment.gap_start, &mut segment.gap_end);
        }
    }
    let make = |segments: &[crate::curve::composite_curve::CompositeCurveSegment]| {
        let mut candidate = composite.clone();
        for (i, segment) in segments.iter().enumerate() {
            candidate.set_segment(i, segment.clone())?;
        }
        Ok::<_, SolidError>(candidate)
    };
    let mut best = make(&segments)?;
    let mut best_score = f64::INFINITY;
    let mut best_shift = 0;
    let previous_domain = previous.natural_interval();
    // Compare exact curve evaluations at the joined curves' knot-span ends and
    // midpoints. This uses neither a tessellation nor a nearest display vertex.
    for shift in 0..segments.len() {
        let mut candidate = make(&segments)?;
        let joined = candidate.make_composite_nurb()?;
        let domain = joined.natural_interval();
        let range = domain.max() - domain.min();
        if !range.is_finite() || range <= 0.0 {
            return Err(SolidError::primitive(
                OP,
                PrimitiveFailure::SectionLoopNoInterval,
            ));
        }
        let (knots, _) = joined.knots(None)?;
        let mut score = 0.0;
        for span in knots.windows(2) {
            let Some((&start, &end)) = span.first().zip(span.get(1)) else {
                continue;
            };
            for t in [start, (start + end) * 0.5] {
                let fraction = (t - domain.min()) / range;
                let p = previous.evaluate_point(previous_domain.evaluate(fraction))?;
                let p = onto.map_or(p, |onto| onto.transform_point(p));
                score += (joined.evaluate_point(t)? - p).length();
            }
        }
        if !score.is_finite() {
            return Err(SolidError::primitive(
                OP,
                PrimitiveFailure::SectionNotFinite,
            ));
        }
        if score < best_score {
            best_score = score;
            best_shift = shift;
            best = candidate;
        }
        // Move the first segment to the end, without a call that can panic.
        let mut rest = std::mem::take(&mut segments).into_iter();
        let first = rest.next();
        segments = rest.chain(first).collect();
    }
    if edges.len() == segments.len() {
        let mut rest = std::mem::take(edges).into_iter();
        let head: Vec<_> = rest.by_ref().take(best_shift).collect();
        *edges = rest.chain(head).collect();
    } else {
        // Missing provenance must only disable the trace, never the geometry.
        edges.clear();
    }
    *composite = best;
    Ok(())
}

pub(super) fn target(primitive: &PrimitiveCreation, brep: BrepId) -> Result<RegionRef> {
    Ok((
        brep,
        primitive
            .region()
            .ok_or_else(|| SolidError::primitive(OP, PrimitiveFailure::NoRegion))?,
    ))
}
/// The surface of a section face of the caller's skin
/// ([`PrimitiveFailure::FaceWithoutSurface`] without one).
fn section_surface(a: &impl PrimitiveAccess, face: FaceRef) -> Result<&Surface> {
    crate::topology::face::p2::surface(a.brep(face.0)?, face.1)?
        .ok_or_else(|| SolidError::primitive(OP, PrimitiveFailure::FaceWithoutSurface))
}

/// The surface of a side face the sweep made: each is made on its swept surface, so one
/// without a surface is the kernel's fault.
fn side_surface(a: &impl PrimitiveAccess, face: FaceRef) -> Result<&Surface> {
    crate::topology::face::p2::surface(a.brep(face.0)?, face.1)?.ok_or_else(|| {
        SolidError::primitive_broken_link(
            OP,
            "a side face the sweep made has no surface, though each is made on its swept surface",
        )
    })
}

/// Whether the faces `made` of `surface` over `domain` leave out a band of the box in u or in v
/// (a piece the face builder dropped) across which the surface spans more than `tol`: measured
/// along the band's middle line, between its two sides, at the middle of the other parameter
/// and at both of its ends, the largest of the three. A band the surface crosses within `tol`
/// everywhere measured (a profile curve shorter than the tolerance) is not counted.
///
/// # Errors
///
/// Those of the face domains and the evaluations.
fn dropped_piece_longer_than(
    a: &impl PrimitiveAccess,
    brep: BrepId,
    surface: &Surface,
    domain: Extent2d,
    made: &[FaceId],
    tol: f64,
) -> Result<bool> {
    let mut boxes = Vec::new();
    for &f in made {
        boxes.push(crate::topology::face::p2::uv_domain(a.brep(brep)?, f)?);
    }
    let k = a.kernel(brep)?;
    let (lo, hi) = (domain.min(), domain.max());
    for along_u in [true, false] {
        let (start, end) = if along_u { (lo.x, hi.x) } else { (lo.y, hi.y) };
        let mut spans: Vec<(f64, f64)> = boxes
            .iter()
            .map(|b| {
                if along_u {
                    (b.min().x, b.max().x)
                } else {
                    (b.min().y, b.max().y)
                }
            })
            .collect();
        spans.sort_by(|p, q| p.0.total_cmp(&q.0));
        // the gaps between the faces' spans, and before the first and after the last
        let slack = 1e-9 * (end - start).abs();
        let mut gaps = Vec::new();
        let mut reached = start;
        for (s0, s1) in spans {
            if s0 > reached + slack {
                gaps.push((reached, s0));
            }
            reached = reached.max(s1);
        }
        if end > reached + slack {
            gaps.push((reached, end));
        }
        for (g0, g1) in gaps {
            let (o0, o1) = if along_u { (lo.y, hi.y) } else { (lo.x, hi.x) };
            let mut widest = 0.0_f64;
            for t in [0.0, 0.5, 1.0] {
                let o = o0 + t * (o1 - o0);
                let at = |g: f64| {
                    if along_u {
                        Point2::new(g, o)
                    } else {
                        Point2::new(o, g)
                    }
                };
                let p = surface.evaluate_point(k, at(g0))?;
                let q = surface.evaluate_point(k, at(g1))?;
                widest = widest.max((q - p).length());
            }
            if widest > tol {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Not upstream: section faces that are planes, three or more, all parallel to the first
/// (within `EFF_ZERO_DEG`) and strictly in order along its normal.
///
/// A skin through them is meant to stay in the slab between the first and last planes.
/// Upstream's chord-length parameters come from the control points' whole motion: where
/// sections move far sideways for a small step along the normal (a carved top's first
/// steps), the height's interpolant overshoots, the skin dips behind its first section's
/// plane and crosses its own cap face, and a union with a body whose face is coplanar
/// with that cap fails. [`SectionPlanes::leaves`] finds that on the chord-length skin's
/// control points; only then is the skin built again at [`SectionPlanes::params`], and that
/// skin is kept only where it reaches less far out of the slab and the sections' box than the
/// chord-length one. [`SectionPlanes::reach`] compares the original control nets. A tighter
/// enclosure ([`SectionPlanes::certified_closer`]) can prove that a plane-distance skin with a
/// wide control net still fits closer to the sections. Plane distances make each section's height
/// exact but can swing its other coordinates far out: a small section half a millimetre
/// before the next and a few millimetres off its centre line (#15863) took the skin many
/// millimetres past every section, where the chord-length skin dips a few hundredths behind
/// its first plane, crossing its own cap. There the ends whose planes the chord-length net goes
/// behind ([`SectionPlanes::behind`]) leave toward their neighbouring sections instead.
struct SectionPlanes {
    origin: Point3,
    unit: Vec3,
    /// Points and outward normals of the two end caps, including a permitted tilt.
    end_planes: [(Point3, Vec3); 2],
    /// The last plane's height above the first along `unit` (non-zero).
    last: f64,
    /// Each plane's height over `last`: 0 at the first section, 1 at the last.
    params: Vec<f64>,
}

impl SectionPlanes {
    /// `None` for sections that are not all on parallel planes in order.
    fn of(a: &impl PrimitiveAccess, faces: &[FaceRef]) -> Result<Option<Self>> {
        use crate::surface::surface::SurfaceKind;
        if faces.len() < 3 {
            return Ok(None);
        }
        let mut planes = Vec::new();
        for &face in faces {
            match section_surface(a, face)?.kind() {
                SurfaceKind::Plane(p) => {
                    let (point, normal, _) = p.is_planar();
                    planes.push((point, normal));
                }
                _ => return Ok(None),
            }
        }
        let Some(&(origin, normal)) = planes.first() else {
            return Ok(None);
        };
        let Ok(unit) = normal.unitize() else {
            return Ok(None);
        };
        let mut heights = Vec::new();
        for &(point, n) in &planes {
            if !unit.is_parallel_to(n, EFF_ZERO_DEG) {
                return Ok(None);
            }
            heights.push(unit.dot(point - origin));
        }
        let Some(&last) = heights.last() else {
            return Ok(None);
        };
        // Strictly in order along the normal, either way (NaN fails every comparison).
        let increasing = heights
            .iter()
            .zip(heights.iter().skip(1))
            .all(|(p, q)| q > p);
        let decreasing = heights
            .iter()
            .zip(heights.iter().skip(1))
            .all(|(p, q)| q < p);
        if !(increasing || decreasing) || !last.is_finite() || last == 0.0 {
            return Ok(None);
        }
        let mut params: Vec<f64> = heights.iter().map(|h| h / last).collect();
        // The ends exactly 0 and 1, as the interpolation's knot vector needs.
        if let Some(f) = params.first_mut() {
            *f = 0.0;
        }
        if let Some(l) = params.last_mut() {
            *l = 1.0;
        }
        if !params.iter().all(|t| t.is_finite()) {
            return Ok(None);
        }
        let Some(&(end_point, end_normal)) = planes.last() else {
            return Ok(None);
        };
        let toward_end = unit * last.signum();
        let end_out = if end_normal.dot(toward_end) > 0.0 {
            end_normal
        } else {
            -end_normal
        };
        Ok(Some(Self {
            origin,
            unit,
            end_planes: [(origin, -normal * last.signum()), (end_point, end_out)],
            last,
            params,
        }))
    }

    /// Whether a control point of `surface` lies farther than `tol` outside the slab
    /// between the first and last planes. A non-rational skin lies in its control points'
    /// convex hull, so with none outside it stays in the slab (within `tol`); a rational
    /// one (positive weights) likewise, read on its Euclidean points.
    fn leaves(&self, surface: &BSplineSurface, tol: f64) -> Result<bool> {
        let (low, high) = if self.last > 0.0 {
            (-tol, self.last + tol)
        } else {
            (self.last - tol, tol)
        };
        let (_, _, points) = surface.control_points()?;
        Ok(points.into_iter().any(|p| {
            let h = self.unit.dot(p.to_euclid() - self.origin);
            // NaN counts as leaving.
            !(h >= low && h <= high)
        }))
    }

    /// How far a control point of `surface` lies outside the slab between the first and last
    /// planes or outside the box `within` (its least and greatest corners), the farthest of
    /// them: 0 when every point is inside both, infinite for a point that is not finite.
    fn reach(&self, surface: &BSplineSurface, within: (Point3, Point3)) -> Result<f64> {
        let (low, high) = if self.last > 0.0 {
            (0.0, self.last)
        } else {
            (self.last, 0.0)
        };
        let (lo, hi) = within;
        let out = |v: f64, a: f64, b: f64| (a - v).max(v - b).max(0.0);
        let (_, _, points) = surface.control_points()?;
        Ok(points.into_iter().fold(0.0_f64, |far, p| {
            let p = p.to_euclid();
            if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
                return f64::INFINITY;
            }
            let h = self.unit.dot(p - self.origin);
            far.max(out(h, low, high))
                .max(out(p.x, lo.x, hi.x))
                .max(out(p.y, lo.y, hi.y))
                .max(out(p.z, lo.z, hi.z))
        }))
    }

    /// Bounds for how far `point` lies beyond either actual end plane. The intervals include
    /// rounding in the point and the signed distance from each cap's own plane.
    fn outside_slab(&self, point: [Ivl; 3]) -> Ivl {
        self.end_planes
            .into_iter()
            .map(|(origin, normal)| {
                point
                    .into_iter()
                    .zip([origin.x, origin.y, origin.z])
                    .zip([normal.x, normal.y, normal.z])
                    .fold(Ivl::from(0.0), |d, ((p, o), n)| {
                        d.add_ulp(p.sub_ulp(Ivl::from(o)).mul_ulp(Ivl::from(n)))
                    })
            })
            .fold(Ivl::from(0.0), |a, b| {
                Ivl::new(a.lo.max(b.lo), a.hi.max(b.hi))
            })
    }

    /// Prove the plane-distance skin stays in the slab and that its maximum reach outside
    /// the slab and section box is smaller than the chord-length skin's departure from the slab.
    /// Also prove regularity before taking that skin: it can stay inside the box while pinching
    /// to a point. This keeps the check for sideways bulges such as #15863 while distinguishing
    /// a bulge on the surface from one on its unrefined control net (#27243).
    fn certified_closer<'a>(
        &self,
        k: &crate::kernel::Kernel,
        chord: impl Iterator<Item = &'a BSplineSurface>,
        plane: impl Iterator<Item = &'a BSplineSurface> + Clone,
        within: (Point3, Point3),
        tol: f64,
    ) -> Result<bool> {
        if !tol.is_finite() {
            return Ok(false);
        }
        let mut upper = 0.0_f64;
        let (lo, hi) = within;
        for surface in plane.clone() {
            for strip in skin_strips(surface) {
                k.check_cancelled(OP)?;
                let Some((rows, slack)) = surface.piece_points(&strip) else {
                    return Ok(false);
                };
                for p in rows.into_iter().flatten() {
                    let [x, y, z] = skin_point_bounds(p, slack);
                    let slab = self.outside_slab([x, y, z]).hi;
                    if slab > tol {
                        return Ok(false);
                    }
                    upper = upper
                        .max(slab)
                        .max(outside_interval(x, lo.x, hi.x).hi)
                        .max(outside_interval(y, lo.y, hi.y).hi)
                        .max(outside_interval(z, lo.z, hi.z).hi);
                }
            }
        }
        let mut witnessed = false;
        'chord: for surface in chord {
            for strip in skin_strips(surface) {
                k.check_cancelled(OP)?;
                let Some((rows, slack)) = surface.piece_points(&strip) else {
                    continue;
                };
                // The four corner controls of a clamped strip are points on the surface.
                // One corner beyond the bound on the entire other skin proves the ordering.
                for row in [rows.first(), rows.last()].into_iter().flatten() {
                    for &p in [row.first(), row.last()].into_iter().flatten() {
                        if self.outside_slab(skin_point_bounds(p, slack)).lo > upper.max(tol) {
                            witnessed = true;
                            break 'chord;
                        }
                    }
                }
            }
        }
        if !witnessed {
            return Ok(false);
        }
        for surface in plane {
            let Some(net) = surface.gw_nurb() else {
                return Ok(false);
            };
            if certify_regular(k, net, 0.0, None)? != Regularity::Regular {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Plane-distance parameters (each section's height is then one linear function of
    /// its parameter, which the interpolation reproduces exactly: the control rows lie
    /// on the planes at their Greville abscissae's heights and the skin in the slab).
    fn params(&self) -> &[f64] {
        &self.params
    }

    /// Which of the two end caps' planes some control point of `surface` between its first
    /// and last rows across the sections lies behind: its signed distance from the cap's own
    /// plane (`end_planes`, a permitted tilt included), along the cap's outward normal, is
    /// positive (both, for a weight that is not positive or a distance that is not a number).
    /// The comparison takes no tolerance; the distance is computed in floating point. Those two
    /// rows are the end sections' own control points, in their planes: with neither, the skin,
    /// in the hull of its control points, reaches no farther behind either end plane than its
    /// end sections do.
    fn behind(&self, surface: &BSplineSurface) -> Result<[bool; 2]> {
        let net = surface.control_point_net()?;
        if net.weights.iter().any(|&w| w.is_nan() || w <= 0.0) {
            return Ok([true, true]);
        }
        // The net is row-major: u rows of v_count points. The rows between the first and the
        // last are the v_count * (u_count - 2) points after the first row.
        let interior = net.v_count.saturating_mul(net.u_count.saturating_sub(2));
        let mut behind = [false, false];
        for &p in net.points.iter().skip(net.v_count).take(interior) {
            for (out, &(origin, normal)) in behind.iter_mut().zip(&self.end_planes) {
                let beyond = normal.dot(p - origin);
                *out |= beyond.is_nan() || beyond > 0.0;
            }
        }
        Ok(behind)
    }
}

/// What [`through_stack`] and [`round_ring`] find of the skins they are given.
enum ThroughStack {
    /// None is shown wrong, or, for an open skin, the sections are no stack of planes in order.
    AsTheyAre,
    /// They are kept, though one could not be looked at closely enough ([`LoftWallsFound`]).
    Unsure(LoftWallsFound),
    /// One is, and these are the skins to take for them.
    Again(Vec<MappedSkin>),
    /// One is, and so is every other try, or none is asked for ([`LoftWalls::Refused`]).
    AllWrong,
}

/// The skins through sections on parallel planes in order, made so that they neither fold back
/// nor turn inside out ([`skinned_surfaces_through_stack`]), where one of `surfaces`, the skins
/// as they are, is shown to ([`stack_skin_is_wrong`]) and none of the new ones is. The walls lean at
/// the sections as their neighbours have them, or, where that is wrong too, stand square there.
fn through_stack(
    a: &impl PrimitiveAccess,
    k: &crate::kernel::Kernel,
    faces: &[FaceRef],
    surfaces: &[MappedSkin],
    layer_curves: &[Vec<BSplineCurve>],
    want_maps: bool,
    walls: LoftWalls,
) -> Result<ThroughStack> {
    let Some(planes) = SectionPlanes::of(a, faces)? else {
        return Ok(ThroughStack::AsTheyAre);
    };
    let stack = Stack {
        origin: planes.origin,
        unit: planes.unit,
        last: planes.last,
        heights: planes.params(),
    };
    let wrong = |skins: &[MappedSkin]| -> Result<bool> {
        for (s, _) in skins {
            if stack_skin_is_wrong(k, s, &stack)? {
                return Ok(true);
            }
        }
        stack_skins_cross(k, &skins.iter().map(|(s, _)| s).collect::<Vec<_>>(), &stack)
    };
    if !wrong(surfaces)? {
        return Ok(ThroughStack::AsTheyAre);
    }
    if walls == LoftWalls::Refused {
        return Ok(ThroughStack::AllWrong);
    }
    for ease in [1.0, 0.0] {
        let again = skinned_surfaces_through_stack(layer_curves, &stack, ease, want_maps)?;
        if !wrong(&again)? {
            return Ok(ThroughStack::Again(again));
        }
    }
    Ok(ThroughStack::AllWrong)
}

/// [`through_stack`] for a closed skin (#34056), whose sections need be no stack: where the skin
/// as it is is shown to run through itself ([`ring_walls`]) it is made again
/// ([`skinned_surface_closed_again`]), leaning at the sections as their neighbours have it or, where
/// that is wrong too, square there: as [`through_stack`] chooses. Whether a wall runs through itself
/// depends on all of it at once, so each is measured, whole, before one is taken. What cannot be made
/// one way cannot be made the other (the lean plays no part in it), and is not tried again.
fn round_ring(
    k: &crate::kernel::Kernel,
    surfaces: &[MappedSkin],
    layer_curves: &[Vec<BSplineCurve>],
    tolerance: f64,
    want_maps: bool,
    walls: LoftWalls,
) -> Result<ThroughStack> {
    // (one skin: sections with holes are refused)
    let found = |skins: &[MappedSkin]| -> Result<RingWalls> {
        for (s, _) in skins {
            let found = ring_walls(k, s, tolerance)?;
            if found != RingWalls::NotWrong {
                return Ok(found);
            }
        }
        Ok(RingWalls::NotWrong)
    };
    match found(surfaces)? {
        RingWalls::Wrong => {}
        RingWalls::NotWrong => return Ok(ThroughStack::AsTheyAre),
        RingWalls::Unconfirmed => return Ok(ThroughStack::Unsure(LoftWallsFound::Unconfirmed)),
        RingWalls::Unchecked => return Ok(ThroughStack::Unsure(LoftWallsFound::Unchecked)),
    }
    if walls == LoftWalls::Refused {
        return Ok(ThroughStack::AllWrong);
    }
    for ease in [1.0, 0.0] {
        let made = layer_curves
            .iter()
            .map(|curves| skinned_surface_closed_again(curves, ease, want_maps))
            .collect::<Result<Vec<_>>>();
        let again = match made {
            // (two neighbouring sections about one middle)
            Err(SolidError::InvalidInput { .. }) => return Ok(ThroughStack::AllWrong),
            made => made?,
        };
        if found(&again)? == RingWalls::NotWrong {
            return Ok(ThroughStack::Again(again));
        }
    }
    Ok(ThroughStack::AllWrong)
}

/// What an error of [`through_stack`] or [`round_ring`] does to the loft. A closed one's is passed
/// on: its skin may be known to run through itself by then. An open one's skins are kept as they
/// are, as they were before anything looked at them, unless the error is never to be dropped.
fn walls_failed(e: SolidError, closed: bool) -> Result<()> {
    if closed || e.is_unported_or_cancelled() {
        return Err(e);
    }
    Ok(())
}

/// Distance of a coordinate interval from the range `[lo, hi]`, including subtraction rounding.
fn outside_interval(p: Ivl, lo: f64, hi: f64) -> Ivl {
    let below = Ivl::from(lo).sub_ulp(p);
    let above = p.sub_ulp(Ivl::from(hi));
    Ivl::new(
        below.lo.max(above.lo).max(0.0),
        below.hi.max(above.hi).max(0.0),
    )
}

/// A linear function's B-spline coefficients are its values at the Greville
/// abscissae. Compare every coefficient, not samples of the skin: by partition
/// of unity the largest discrepancy bounds the change everywhere. Keep the
/// section basis untouched, including the knot maps used for face tracing.
fn reduce_affine_skin(surface: &mut BSplineSurface) -> Result<()> {
    use crate::nurbs::math::gamma;
    use crate::nurbs::srf_basic;

    let Some(net) = surface.gw_nurb() else {
        return Ok(());
    };
    // A single Bezier span has no breaks to remove. Keep its degree so
    // adjacent panels retain matching bases for shared-edge edits.
    if net.n() <= net.p() || net.is_rational() || net.p() == 0 {
        return Ok(());
    }
    let (Some(first), Some(last)) = (net.rows().next(), net.rows().last()) else {
        return Ok(());
    };
    // Free skins are clamped on [0,1]. Limit the reduction to roundoff
    // relative to the local run, never the distance to the world origin.
    let knots = net.u_knots();
    if !knots.iter().take(net.p() + 1).all(|&u| u == 0.0)
        || !knots.iter().rev().take(net.p() + 1).all(|&u| u == 1.0)
    {
        return Ok(());
    }
    for (i, row) in net.rows().enumerate().skip(1).take(net.n() - 1) {
        let t = surface.greville_abscissa(SurfParamType::U, i)?;
        for ((a, b), p) in first.iter().zip(last).zip(row) {
            let d = Vec3::new(b.x - a.x, b.y - a.y, b.z - a.z);
            let r = Vec3::new(p.x - a.x, p.y - a.y, p.z - a.z) - d * t;
            let limit = gamma(32) * d.length();
            if !(limit.is_finite() && r.length() <= limit) {
                return Ok(());
            }
        }
    }
    let ruled = srf_basic::Surface::new(
        vec![first.to_vec(), last.to_vec()],
        1,
        net.q(),
        vec![0.0, 0.0, 1.0, 1.0],
        net.v_knots().to_vec(),
    )?;
    *surface = BSplineSurface::from_nurb(ruled, false);
    Ok(())
}

fn skin_point_bounds(p: Point3, slack: f64) -> [Ivl; 3] {
    [p.x, p.y, p.z].map(|x| Ivl::from(x).add_ulp(Ivl::new(-slack, slack)))
}

/// Bisect to eighths across the skin: a cubic can dip and return before the first quarter.
/// Boehm knot insertion bounds each strip by its local hull of positive-weight controls.
fn skin_strips(surface: &BSplineSurface) -> impl Iterator<Item = Extent2d> {
    let domain = surface.natural_uv_domain();
    let (a, b) = (domain.min(), domain.max());
    let mid = a.x.midpoint(b.x);
    let left = a.x.midpoint(mid);
    let right = mid.midpoint(b.x);
    [(a.x, left), (left, mid), (mid, right), (right, b.x)]
        .into_iter()
        .flat_map(move |(start, end)| {
            let split = start.midpoint(end);
            [
                Extent2d::from_bounds(start, a.y, split, b.y),
                Extent2d::from_bounds(split, a.y, end, b.y),
            ]
        })
}

/// Parameters for `CreateBlendPrimitive`.
#[derive(Debug, Clone, Copy)]
pub struct BlendPrimitiveOptions {
    /// Requested blend continuity.
    pub curvature: CurvatureType,
    /// Smooth or cusped ends.
    pub ends: BlendEndType,
    /// 0 guesses directions; 1 matches starts; 2 matches start to end.
    pub curves_direction: u64,
    /// Starting takeoff length.
    pub start_tangent_length: f64,
    /// Ending takeoff length (divided by the start, including zero, upstream).
    pub end_tangent_length: f64,
}

// Keep the derived curve dispatch here: the upstream SM_CAST_PTR checks the
// inheritance chain without slicing SmLine/conics to their cached NURB base.
fn swung_curve_scale(
    kernel: &crate::kernel::Kernel,
    path: &Curve,
    profile: &Curve,
    approx_tol: f64,
) -> Result<f64> {
    let mut point = profile.evaluate_point(kernel, profile.natural_interval().min())?;
    let normal = Vec3::Y;
    let d = -point.dot(normal);
    let property = path.global_property_analysis(
        kernel,
        &profile.natural_interval(),
        CurvePropertyType::PlaneIntersection,
        approx_tol,
        &PropertyAnalysisOptions {
            property_value: Some(d),
            opt_vectors: &[normal],
            handle: Some(GeometryHandle(path.natural_interval())),
            ..Default::default()
        },
    )?;
    if let Some(solution) = property.solutions.get(0) {
        point = path.evaluate_point(kernel, solution.start.param(0)?)?;
    }
    Ok((1.0 / point.x).abs())
}

// CreateSwungSurface queries GetOrCreateGwNurbPointer on each original
// derived curve. Copying a lazy SmLine's empty base would lose its MakeNurb.
fn swung_nurb(kernel: &crate::kernel::Kernel, curve: &Curve) -> Result<BSplineCurve> {
    super::geometry::bspline_with_nurb(kernel, curve)?
        .ok_or_else(|| SolidError::invalid_input(OP, "non B-spline swung input"))
}

fn swung_surface(
    kernel: &crate::kernel::Kernel,
    path: &Curve,
    profile: &Curve,
    scale: f64,
) -> Result<BSplineSurface> {
    // The native builder obtains section data before trajectory data.
    let profile = swung_nurb(kernel, profile)?;
    let path = swung_nurb(kernel, path)?;
    BSplineSurface::create_swung_surface(&profile, &path, scale)
}

impl PrimitiveCreation {
    /// Build swung surfaces for every B-spline-compatible path/profile pair.
    /// Only pair (0,0) initializes the scale, even if earlier slots were skipped.
    pub fn create_swung_primitive(
        &mut self,
        a: &mut impl PrimitiveAccess,
        brep: BrepId,
        paths: &[Option<Curve>],
        profiles: &[Option<Curve>],
        scale: f64,
        approx_tol: f64,
    ) -> Result<()> {
        self.init_entity_maps();
        let _ = target(self, brep)?;
        let mut curve_scale = 0.0;
        let mut faces = Vec::new();
        for (i, path) in paths.iter().enumerate() {
            let Some(path) = path.as_ref() else {
                continue;
            };
            if !path.is_kind_of(BSplineCurve::TYPE) {
                continue;
            }
            for (j, profile) in profiles.iter().enumerate() {
                let Some(profile) = profile.as_ref() else {
                    continue;
                };
                if !profile.is_kind_of(BSplineCurve::TYPE) {
                    continue;
                }
                if i == 0 && j == 0 {
                    curve_scale = swung_curve_scale(a.kernel(brep)?, path, profile, approx_tol)?;
                }
                let surface = swung_surface(a.kernel(brep)?, path, profile, scale * curve_scale)?;
                let surface = Surface::from(surface);
                // (a B-spline surface just made: never lazy)
                let domain = surface.natural_uv_domain_if_built();
                a.surface_faces(brep, surface, domain, &mut faces)?;
            }
        }
        Ok(())
    }

    /// Loft matching loops of faces, or the supplied sequence of profile curves.
    /// `new_faces` is reset before any failing call, as upstream.
    pub fn create_skin_from_faces(
        &mut self,
        a: &mut impl PrimitiveAccess,
        brep: BrepId,
        faces: &[FaceRef],
        profiles: &[BSplineCurve],
        approx_tol: f64,
        degree: usize,
        new_faces: &mut Vec<FaceId>,
    ) -> Result<()> {
        self.create_skin_from_faces_traced(
            a,
            brep,
            faces,
            profiles,
            approx_tol,
            degree,
            [SkinEnd::Free; 2],
            SkinStarts::default(),
            false,
            new_faces,
            None,
        )
    }

    /// [`PrimitiveCreation::create_skin_from_faces`], also tracing which profile curves
    /// each new face was swept from into `trace` when given (not upstream:
    /// [`super::skin_sources`], tangency-labs/solidcore#3139). The faces and surfaces are
    /// those `create_skin_from_faces` makes; the trace adds no failure.
    ///
    /// `ends` says how the skin leaves its first section and arrives at its last (not
    /// upstream). With both [`SkinEnd::Free`] the skin is `create_skin_from_faces`'s; a
    /// [`SkinEnd::Square`] end leaves square to its section's plane
    /// ([`crate::sweep::skin_ends::end_tangents_of`]), every loop of the section alike.
    ///
    /// `starts.matched` says the sections come matched, wound and started alike (not upstream:
    /// [`crate::sweep::loft_sections::match_loft_section_runs`]): a section whose plane turns
    /// from the one before is then skinned as given, where otherwise it is turned round when it
    /// faces back from the step between the sections' centroids and its start moves to the
    /// cyclic shift nearest the section before it (`align_section_loop`). Either would undo the
    /// match's pairing: the match winds by the planes' normals, not by that step.
    ///
    /// With `leave_out_lines` a wall between curves on one straight line, which has no area, is
    /// left out, and the walls beside it are made (tangency-labs/solidcraft#32998): for a skin
    /// without caps, whose walls need not close. Where all of them lie on lines, none is left out.
    ///
    /// # Errors
    ///
    /// Those of [`PrimitiveCreation::create_skin_from_faces`]; for a square end, those of
    /// [`crate::sweep::skin_ends::end_tangents_of`] (sections that are not planar, an
    /// end with no side to leave to) and of
    /// [`crate::sweep::skin_ends::skin_with_end_tangents`].
    #[allow(clippy::too_many_arguments)] // upstream's arguments, the ends and the trace
    pub fn create_skin_from_faces_traced(
        &mut self,
        a: &mut impl PrimitiveAccess,
        brep: BrepId,
        faces: &[FaceRef],
        profiles: &[BSplineCurve],
        approx_tol: f64,
        degree: usize,
        ends: [SkinEnd; 2],
        starts: SkinStarts,
        leave_out_lines: bool,
        new_faces: &mut Vec<FaceId>,
        mut trace: Option<&mut SkinTrace>,
    ) -> Result<()> {
        self.init_entity_maps();
        new_faces.clear();
        let _ = target(self, brep)?;
        // Not upstream (#34056): a closed skin has no ends, so both are closed or neither.
        let closed = ends.contains(&SkinEnd::Closed);
        if closed && ends != [SkinEnd::Closed; 2] {
            return Err(SolidError::sweep(OP, SweepFailure::LoftClosedWithEnds));
        }
        // (said before any section is read: two sections close only onto themselves)
        let sections = if faces.is_empty() {
            profiles.len()
        } else {
            faces.len()
        };
        if closed && sections < CLOSED_SKIN_FEWEST_SECTIONS {
            return Err(SolidError::sweep(
                OP,
                SweepFailure::LoftClosedSections { sections },
            ));
        }
        let mut skin_curves = Vec::new();
        let mut layers = Vec::new();
        let mut layer_count = 0;
        // (the trace: each section loop's spans, by layer, and the first reason it fails)
        let mut loop_spans: Vec<(usize, LoopSpans)> = Vec::new();
        let mut untraced: Option<NotTraced> = None;
        let mut previous_section: Option<(Point3, Vec3)> = None;
        let mut previous_loops: Vec<BSplineCurve> = Vec::new();
        // (the centre of each of those loops that is one full circle)
        let mut previous_circles: Vec<Option<Point3>> = Vec::new();
        // (the ends: each section's plane as its faces give it, before any turning)
        let mut section_planes: Vec<Option<(Point3, Vec3)>> = Vec::new();
        // (not upstream: how far each section's centroid may be from its point, 0 where it is
        // integrated or a polygon's)
        let mut section_radii: Vec<f64> = Vec::new();
        let mut previous_radius = 0.0;
        // Not upstream (#34056): a closed skin's sections are followed from the one its facing
        // is told from, then put back in the order given.
        let chain_start = if closed {
            closed_chain_start(a, brep, faces)?
        } else {
            0
        };
        let chain = moved_round(faces.to_vec(), chain_start);
        for (i, &face) in chain.iter().enumerate() {
            let normal = section_normal(a, brep, face)?;
            let planar = matches!(
                section_surface(a, face)?.kind(),
                crate::surface::surface::SurfaceKind::Plane(_)
            );
            let composites = a.face_composites_with_edges(face)?;
            let mut radius = 0.0;
            let mut section = if planar {
                let found = match linear_section_centroid(&composites, normal)? {
                    Some(c) => Some((c, 0.0)),
                    None => curved_section_centroid(a.kernel(brep)?, &composites, normal)?,
                };
                let centroid = match found {
                    Some((c, r)) => {
                        radius = r;
                        c
                    }
                    None => integrated_centroid(a, face)?,
                };
                Some((centroid, normal))
            } else {
                None
            };
            section_planes.push(section);
            section_radii.push(radius);
            let mut reverse = false;
            let mut align = false;
            let mut onto = None;
            if let (Some((mut point, previous_normal)), Some((mut centroid, normal))) =
                (previous_section, section)
            {
                let mut direction = centroid - point;
                let mut before = previous_normal.dot(direction);
                let mut after = normal.dot(direction);
                // (not upstream) a side either centroid's enclosure leaves open (the step's
                // height over either plane within their distances): both centroids
                // integrated, as upstream takes them
                let margin = radius + previous_radius;
                if margin > 0.0 && !(before.abs() > margin && after.abs() > margin) {
                    if let Some(&previous_face) = i.checked_sub(1).and_then(|j| chain.get(j)) {
                        point = integrated_centroid(a, previous_face)?;
                        if let Some(Some(plane)) =
                            i.checked_sub(1).and_then(|j| section_planes.get_mut(j))
                        {
                            plane.0 = point;
                        }
                        if let Some(r) = i.checked_sub(1).and_then(|j| section_radii.get_mut(j)) {
                            *r = 0.0;
                        }
                    }
                    centroid = integrated_centroid(a, face)?;
                    radius = 0.0;
                    if let Some(Some(plane)) = section_planes.last_mut() {
                        plane.0 = centroid;
                    }
                    if let Some(r) = section_radii.last_mut() {
                        *r = 0.0;
                    }
                    section = Some((centroid, normal));
                    direction = centroid - point;
                    before = previous_normal.dot(direction);
                    after = normal.dot(direction);
                }
                // (a closed skin's steps are all judged as the one that closes it)
                let within = if closed {
                    facing_within(a.brep(brep)?.tolerance(), direction)
                } else {
                    0.0
                };
                reverse = faces_back(before, after, within);
                // Preserve the caller's correspondence byte for byte on ordinary
                // parallel sections. Turns need a new seam as well as winding.
                align = reverse || !previous_normal.is_parallel_to(normal, EFF_ZERO_DEG);
                if reverse {
                    section = Some((centroid, -normal));
                }
                // Not upstream (#34056): a closed skin's sections are paired each in its own
                // plane. An open skin's keep the pairing they were built and saved with.
                if closed {
                    let facing = if reverse { -normal } else { normal };
                    onto = Some(section_onto((point, previous_normal), (centroid, facing)));
                }
            }
            if i == 0 {
                layer_count = composites.len();
            } else if layer_count != composites.len() {
                return Err(SolidError::primitive(
                    OP,
                    PrimitiveFailure::SectionLayersDiffer {
                        first: layer_count,
                        this: composites.len(),
                    },
                ));
            }
            let mut current_loops = Vec::new();
            let mut current_circles = Vec::new();
            for (j, (mut composite, mut edges)) in composites.into_iter().enumerate() {
                let circle = loop_circle_centre(&composite);
                // Matched sections are wound and started as the match pairs them: kept.
                if align && !starts.matched {
                    if let Some(previous) = previous_loops.get(j) {
                        align_section_loop(
                            a.kernel(brep)?,
                            &mut composite,
                            &mut edges,
                            previous,
                            onto.as_ref(),
                            reverse,
                        )?;
                    }
                } else if let (false, true, Some(centre), Some(Some(previous_centre))) = (
                    starts.matched,
                    starts.align_circle_seams,
                    circle,
                    previous_circles.get(j),
                ) {
                    // (not upstream) a circle after a circle has no corner to pair: where it
                    // starts is only where it was drawn from. Started at another angle than the
                    // circle before, its wall would twist (a bore between two circles drawn from
                    // +x and +y, found by SCX's truth catalogue), so it is started again at the
                    // angle the circle before starts at (`circle_turned_to`, towards the circle
                    // before's start moved by the step between the centres). A circle started
                    // there already keeps its curve as it is. With `align_circle_seams` false the
                    // circle keeps its start, as drawn (a ruled skin between circles drawn a
                    // quarter turn apart: a hyperboloid).
                    if let Some(previous) = previous_loops.get(j) {
                        let from = previous.evaluate_point(previous.natural_interval().min())?;
                        let target = centre + (from - *previous_centre);
                        let tol = a.brep(brep)?.tolerance();
                        if let Some(turned) =
                            circle_turned_to(a.kernel(brep)?, &composite, centre, target, tol)?
                        {
                            composite = turned;
                        }
                    }
                }
                let (joined, breaks) = composite.make_composite_nurb_with_breaks()?;
                if untraced.is_none() {
                    let segments = edges.into_iter().map(Segment::Edge).collect();
                    loop_spans.push((j, LoopSpans::new(&composite, breaks, segments)?));
                }
                current_loops.push(joined.clone());
                current_circles.push(circle);
                skin_curves.push(joined);
                layers.push(j);
            }
            previous_section = section;
            previous_radius = radius;
            previous_loops = current_loops;
            previous_circles = current_circles;
        }
        // Not upstream (#34056): each loop of a closed skin closes into a shell of its own; the
        // shells are not yet made one solid, so sections with holes are refused.
        if closed && layer_count > 1 {
            return Err(SolidError::sweep(OP, SweepFailure::LoftClosedHoles));
        }
        // Not upstream (#34056): the closing step, from the chain's last section back to its first,
        // is judged as each step was: a section facing back from the one before is turned round,
        // but the first section is paired with the second as given, so a last section that
        // faces back from it would fold the skin where it closes.
        if closed {
            if let (Some((mut last, last_normal)), Some(Some((mut first, first_normal)))) =
                (previous_section, section_planes.first().copied())
            {
                let mut step = first - last;
                let (mut before, mut after) = (last_normal.dot(step), first_normal.dot(step));
                // (as each step) a side either centroid's enclosure leaves open: both
                // centroids integrated
                let margin = section_radii.first().copied().unwrap_or(0.0)
                    + section_radii.last().copied().unwrap_or(0.0);
                if margin > 0.0 && !(before.abs() > margin && after.abs() > margin) {
                    if let (Some(&first_face), Some(&last_face)) = (chain.first(), chain.last()) {
                        first = integrated_centroid(a, first_face)?;
                        last = integrated_centroid(a, last_face)?;
                        step = first - last;
                        (before, after) = (last_normal.dot(step), first_normal.dot(step));
                    }
                }
                // A half ring's last section lies in its first one's plane, facing the other way,
                // so the closing step lies in both: which side rounding puts it on says nothing.
                let within = facing_within(a.brep(brep)?.tolerance(), step);
                if faces_back(before, after, within) {
                    return Err(SolidError::sweep(OP, SweepFailure::LoftClosedFacesBack));
                }
            }
        }
        if chain_start > 0 {
            // (one loop a section: holes were refused above)
            let back = faces.len().saturating_sub(chain_start);
            skin_curves = moved_round(skin_curves, back);
            loop_spans = moved_round(loop_spans, back);
        }
        if faces.is_empty() {
            skin_curves.extend_from_slice(profiles);
            layer_count = 1;
            layers.resize(skin_curves.len(), 0);
            // (the trace: the open loops the skin recorded, one per profile, all one layer)
            if let Some(t) = trace.as_deref_mut() {
                let open = std::mem::take(&mut t.open_loops);
                if open.len() == profiles.len() {
                    loop_spans.extend(open.into_iter().map(|l| (0, l)));
                } else {
                    untraced = Some(NotTraced::OpenProfiles);
                }
            }
        }
        // (the trace: where each section's knots went, when asked; the surface is the same
        // either way)
        let want_maps = untraced.is_none();
        // Not upstream: the directions square ends leave along, every layer alike. Free ends
        // ask nothing of the sections.
        let end_tangents = if ends == [SkinEnd::Free; 2] || closed {
            [None, None]
        } else if faces.is_empty() {
            // Open (or non-planar wire) profiles have no faces: certify planes and arc-length
            // centroids directly on the profile curves (tangency-labs/solidcore#3738).
            let tol = a.brep(brep)?.tolerance();
            open_end_tangents(a.kernel(brep)?, profiles, ends, tol)?
        } else {
            // (not upstream) the end sections and their neighbours with their integrated
            // centroids, as upstream takes them: a square end compares a centre's height with
            // the tolerance
            let last = section_planes.len().saturating_sub(1);
            for j in [0, 1, last.saturating_sub(1), last] {
                if section_radii.get(j).is_some_and(|&r| r > 0.0) {
                    if let Some(&face) = faces.get(j) {
                        let centroid = integrated_centroid(a, face)?;
                        if let Some(Some(plane)) = section_planes.get_mut(j) {
                            plane.0 = centroid;
                        }
                        if let Some(r) = section_radii.get_mut(j) {
                            *r = 0.0;
                        }
                    }
                }
            }
            end_tangents_of(&section_planes, ends, a.brep(brep)?.tolerance())?
        };
        // Not upstream: a drafted end leans outward from one loop's inside; a hole's inside is
        // the other way, so not with holes.
        if layer_count > 1 && end_tangents.iter().flatten().any(|e| e.angle != 0.0) {
            return Err(SolidError::invalid_input(
                OP,
                "a drafted loft end needs sections without holes",
            ));
        }
        // Not upstream: an angle or a strength at an end conditions both ends of the free skin
        // once it is built. An angle turns about one loop's tangent: not with holes.
        let leaves = leaves_of(ends)?;
        if let Some([first, last]) = leaves.map(|l| l.map(|l| l.angle != 0.0)) {
            if (first || last) && layer_count > 1 {
                return Err(SolidError::sweep(
                    OP,
                    SweepFailure::LoftEndAngleWithHoles { first, last },
                ));
            }
        }
        // The certificate covers one wall. Leave conditioning rebuilds the checked wall below.
        let can_certify_wall = layer_count == 1 && leaves.is_none();
        // Each layer's skin at chord-length parameters, as upstream.
        let skin = |k: &crate::kernel::Kernel, curves: &[BSplineCurve], params: Option<&[f64]>| {
            // Not upstream (#34056): closed, periodic across the sections at its own parameters.
            if closed {
                return skinned_surface_closed(curves, want_maps);
            }
            if end_tangents.iter().any(Option::is_some) {
                return skinned_surface_with_end_tangents(
                    curves,
                    end_tangents,
                    degree,
                    approx_tol,
                    params,
                    starts.homogeneous_spacing,
                    want_maps,
                );
            }
            BSplineSurface::create_skinned_surface_mapped(
                k,
                curves,
                SkinnedSurfaceOptions {
                    approx_tol,
                    degree,
                    deriv_surfs: Some([None, None]),
                    section_params: params,
                    homogeneous_spacing: starts.homogeneous_spacing,
                    ..Default::default()
                },
                want_maps,
            )
        };
        let mut layer_curves = Vec::new();
        let mut surfaces = Vec::new();
        for layer in 0..layer_count {
            let curves: Vec<BSplineCurve> = skin_curves
                .iter()
                .zip(&layers)
                .filter(|(_, l)| **l == layer)
                .map(|(c, _)| c.clone())
                .collect();
            surfaces.push(skin(a.kernel(brep)?, &curves, None)?);
            layer_curves.push(curves);
        }
        // Not upstream: sections on parallel planes whose chord-length skin leaves the slab
        // between the first and last planes are skinned at their planes' distances, every
        // layer alike, where that skin reaches less far out (`SectionPlanes`). A failure of
        // that check or of that second build keeps the chord-length skins, as upstream builds
        // them; only cancellation and unported calls stop the loft.
        // Where the plane-distance skin is not taken and the ends are free, the chord-length
        // nets themselves decide (#15863): the end caps whose planes some interior control
        // row of a layer's chord-length net lies behind are the ends that leave toward their
        // neighbouring sections (`skinned_surface_with_chord_ends`), every layer alike. That
        // one skin is built, and a failure to build it stops the loft with its cause; a net
        // behind neither plane keeps the chord-length skins, bit for bit.
        // (an end the caller conditions keeps its condition, on upstream's compatible sections)
        let free_ends = end_tangents.iter().all(Option::is_none) && leaves.is_none();
        let plan = (|| -> Result<SkinPlan<_>> {
            // (a closed skin's parameters are its closed chain's: no other plan)
            if closed {
                return Ok(SkinPlan::ChordLength);
            }
            let Some(planes) = SectionPlanes::of(&*a, faces)? else {
                return Ok(SkinPlan::ChordLength);
            };
            let tol = a.brep(brep)?.tolerance();
            let mut leaves = false;
            for (s, _) in &surfaces {
                leaves = leaves || planes.leaves(s, tol)?;
            }
            if !leaves {
                return Ok(SkinPlan::ChordLength);
            }
            let mut again = Vec::new();
            for curves in &layer_curves {
                again.push(skin(a.kernel(brep)?, curves, Some(planes.params()))?);
            }
            // The box of the sections' control points, which holds the sections.
            let (mut lo, mut hi) = (
                Point3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY),
                Point3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
            );
            for curve in layer_curves.iter().flatten() {
                for p in curve.control_points()? {
                    let p = p.to_euclid();
                    lo = Point3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
                    hi = Point3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
                }
            }
            let (mut chord, mut plane) = (0.0_f64, 0.0_f64);
            for (s, _) in &surfaces {
                chord = chord.max(planes.reach(s, (lo, hi))?);
            }
            for (s, _) in &again {
                plane = plane.max(planes.reach(s, (lo, hi))?);
            }
            let closer = plane < chord
                || (can_certify_wall
                    && planes.certified_closer(
                        a.kernel(brep)?,
                        surfaces.iter().map(|(s, _)| s),
                        again.iter().map(|(s, _)| s),
                        (lo, hi),
                        tol,
                    )?);
            if closer {
                return Ok(SkinPlan::PlaneDistances(again, planes.params().to_vec()));
            }
            if !free_ends {
                return Ok(SkinPlan::ChordLength);
            }
            // The ends some layer's chord-length net goes behind: only those leave toward
            // their neighbours, every layer alike.
            let mut left = [false, false];
            for (s, _) in &surfaces {
                let [first, last] = planes.behind(s)?;
                left = [left[0] || first, left[1] || last];
            }
            Ok(if left == [false, false] {
                SkinPlan::ChordLength
            } else {
                SkinPlan::ChordEnds(left)
            })
        })();
        // The parameters the skins were made at: chord-length ones (`None`) or the planes'.
        let mut made_at: Option<Vec<f64>> = None;
        match plan {
            Ok(SkinPlan::PlaneDistances(again, params)) => {
                surfaces = again;
                made_at = Some(params);
            }
            Ok(SkinPlan::ChordEnds(left)) => {
                // (free ends only: no leave rebuilds this skin below, so it is never asked
                // for its parameters)
                let mut chord_ends = Vec::new();
                for curves in &layer_curves {
                    chord_ends.push(skinned_surface_with_chord_ends(
                        curves,
                        left,
                        degree,
                        approx_tol,
                        None,
                        starts.homogeneous_spacing,
                        want_maps,
                    )?);
                }
                surfaces = chord_ends;
            }
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Ok(SkinPlan::ChordLength) | Err(_) => {}
        }
        // Not upstream: a skin shown to fold back through a section's plane or itself, or to turn
        // inside out between two sections, is made again as one that cannot, every layer alike
        // (tangency-labs/solidcraft#38194). Where that is wrong too the loft is refused; an error on
        // the way there is [`walls_failed`]'s.
        // The caller may ask for the skins as they are, or for the refusal at once. A closed skin is
        // asked by a rule of its own (#34056): it is cubic whatever the degree, it closes, and its
        // sections need not be parallel.
        let walls = a.kernel(brep)?.caches.loft_walls.get();
        if free_ends && (closed || degree >= 3) && walls != LoftWalls::AsTheyAre {
            let k = a.kernel(brep)?;
            let found = if closed {
                let tolerance = a.brep(brep)?.tolerance();
                round_ring(k, &surfaces, &layer_curves, tolerance, want_maps, walls)
            } else {
                through_stack(&*a, k, faces, &surfaces, &layer_curves, want_maps, walls)
            };
            match found {
                Ok(ThroughStack::Again(again)) => {
                    surfaces = again;
                    a.kernel(brep)?.note_loft_walls(LoftWallsFound::MadeAgain);
                }
                Ok(ThroughStack::Unsure(found)) => a.kernel(brep)?.note_loft_walls(found),
                Ok(ThroughStack::AllWrong) => {
                    return Err(SolidError::invalid_input(OP, WALLS_CROSS));
                }
                Err(e) => walls_failed(e, closed)?,
                Ok(ThroughStack::AsTheyAre) => {}
            }
        }
        // Not upstream: both ends conditioned against each layer's free skin as built, at the
        // same parameters, when an end asks for an angle or a strength.
        if let Some(leaves) = leaves {
            // The conditioned skin is cubic: today's must be the cubic one too, or the default
            // would not be today's loft.
            let sections = layer_curves.first().map_or(0, Vec::len);
            let across = sections.saturating_sub(1);
            if degree.min(across) != across.min(3) {
                return Err(SolidError::sweep(
                    OP,
                    SweepFailure::LoftEndDegree { degree, sections },
                ));
            }
            for ((surface, maps), curves) in surfaces.iter_mut().zip(&layer_curves) {
                (*surface, *maps) = skinned_surface_leaving(
                    curves,
                    surface,
                    leaves,
                    approx_tol,
                    made_at.as_deref(),
                    starts.homogeneous_spacing,
                    want_maps,
                )?;
                // Not upstream: a conditioned wall that folds is refused in every mode.
                leave_regular(a.kernel(brep)?, surface, leaves)?;
            }
        }
        // Not upstream: a skin whose net turns back across the sections is refined there
        // (#11759).
        for (surface, _) in &mut surfaces {
            if free_ends {
                reduce_affine_skin(surface)?;
            }
            if let Some(refined) = refined_across_sections(a.kernel(brep)?, surface)? {
                *surface = refined;
            }
        }
        let mut traced: Vec<(FaceId, Vec<usize>)> = Vec::new();
        let mut made = Vec::new();
        for (layer, (surface, maps)) in surfaces.into_iter().enumerate() {
            // (the trace: the surface's knots across the sections, V)
            let surface_knots = trace
                .is_some()
                .then(|| surface.knots(SurfParamType::V, None).map(|(k, _)| k));
            let surface = Surface::from(surface);
            // (a B-spline surface just made: never lazy)
            let domain = surface.natural_uv_domain_if_built();
            // fork c8f6a31 (WR-662): SER(CreateFacesFromSurface(..)).
            // Only joins between exact line segments get the finer angle rule.
            // Curved and fitted section joints retain ordinary continuity splits.
            let vertices: Vec<f64> = loop_spans
                .iter()
                .filter(|(l, _)| *l == layer)
                .zip(maps.iter().flatten())
                .flat_map(|((_, spans), map)| {
                    spans
                        .linear_breaks
                        .iter()
                        .filter_map(move |&b| map.as_ref()?.get(b))
                })
                .collect();
            let lines = if leave_out_lines {
                Some(a.brep(brep)?.tolerance())
            } else {
                None
            };
            a.skin_faces(brep, surface, domain, &vertices, lines, &mut made)?;
            new_faces.extend_from_slice(&made);
            if trace.is_some() && untraced.is_none() {
                let sections: Vec<&LoopSpans> = loop_spans
                    .iter()
                    .filter(|(l, _)| *l == layer)
                    .map(|(_, s)| s)
                    .collect();
                let found = match (surface_knots, face_v_intervals(&*a, brep, &made)) {
                    (Some(Ok(knots)), Some(intervals)) => {
                        let edge_curves = trace
                            .as_deref()
                            .map_or(&[][..], |t| t.edge_curves.as_slice());
                        let maps = maps.as_deref().unwrap_or(&[]);
                        layer_sources(edge_curves, &sections, maps, &knots, &intervals)
                    }
                    (Some(Err(_)) | None, _) => Err(NotTraced::SurfaceKnotsUnreadable),
                    (_, None) => Err(NotTraced::FaceDomainUnreadable),
                };
                match found {
                    Ok(mut layer_faces) => traced.append(&mut layer_faces),
                    Err(why) => untraced = Some(why),
                }
            }
        }
        if let Some(t) = trace {
            t.sources = Some(match untraced {
                Some(why) => SkinSources::NotTraced { why },
                None => SkinSources::Traced(traced),
            });
        }
        Ok(())
    }

    /// Construct a blend and add its face, preserving the ignored face status.
    pub fn create_blend_primitive(
        &mut self,
        a: &mut impl PrimitiveAccess,
        brep: BrepId,
        first: Option<EdgeuseId>,
        second: Option<EdgeuseId>,
        output: &mut Option<FaceId>,
        options: BlendPrimitiveOptions,
    ) -> Result<()> {
        self.init_entity_maps();
        let _ = target(self, brep)?;
        let flag = match options.curvature {
            CurvatureType::NoCurvature => 1,
            CurvatureType::G3FromSurface => 3,
            _ => 2,
        };
        let mut derivatives = DerivSurfDefinition {
            curvature_type: options.curvature,
            blend_end_type: options.ends,
            start_tan_length: options.start_tangent_length,
            end_tan_scale: options.end_tangent_length / options.start_tangent_length,
            ..Default::default()
        };
        let surface = a.with_primitive_brep(brep, |kernel, model| {
            crate::topology::brep::p1::create_edge_edge_blend(
                kernel,
                flag,
                model,
                first,
                None, // Both edge uses belong to this primitive's B-rep.
                second,
                options.curves_direction,
                Some(&mut derivatives),
            )
        })?;
        a.set_editing(brep, true)?;
        // (a B-spline surface just made: never lazy)
        let domain = surface.natural_uv_domain_if_built();
        // fork c8f6a31 (WR-662): SER(pBrep->CreateFaceFromSurface(..)).
        a.surface_face(brep, surface, domain, output)?;
        Ok(())
    }

    /// Sweep copies of the profiles along the path, optionally scaling and capping.
    /// Only `side_faces` is reset; cap output slots retain their upstream lifetime.
    /// The scale reference retains its derived curve dispatch; path and scale use
    /// B-spline copies, as in the upstream constructor.
    pub fn create_curve_sweep(
        &mut self,
        a: &mut impl PrimitiveAccess,
        brep: BrepId,
        profiles: &[Option<Curve>],
        path: &BSplineCurve,
        scale_reference: Option<&Curve>,
        scale_curve: Option<&BSplineCurve>,
        approx_tol: f64,
        options: SweepOptions,
        test_continuity: bool,
        start_faces: &mut Vec<FaceId>,
        side_faces: &mut Vec<FaceId>,
        end_faces: &mut Vec<FaceId>,
    ) -> Result<()> {
        self.curve_sweep(
            a,
            brep,
            profiles,
            path,
            scale_reference,
            scale_curve,
            approx_tol,
            options,
            test_continuity,
            start_faces,
            side_faces,
            end_faces,
            None,
        )
    }

    /// [`create_curve_sweep`](Self::create_curve_sweep) that also reports where it
    /// placed the profile (the SolidCraft fork's `pOptPlacements`, tangency-labs/smlib
    /// 5d3939e, WR-523, #1450): the rigid motions carrying the profile curves as given
    /// onto the sweep's first, middle and last sections (of the first composite; all
    /// share the path and its start frame). The B-rep and faces are the same as
    /// [`create_curve_sweep`](Self::create_curve_sweep)'s.
    ///
    /// # Errors
    ///
    /// `InvalidInput` with a scale curve (its sections are no rigid images of the
    /// profile); otherwise those of [`create_curve_sweep`](Self::create_curve_sweep).
    pub fn create_curve_sweep_with_placements(
        &mut self,
        a: &mut impl PrimitiveAccess,
        brep: BrepId,
        profiles: &[Option<Curve>],
        path: &BSplineCurve,
        scale_reference: Option<&Curve>,
        scale_curve: Option<&BSplineCurve>,
        approx_tol: f64,
        options: SweepOptions,
        test_continuity: bool,
        start_faces: &mut Vec<FaceId>,
        side_faces: &mut Vec<FaceId>,
        end_faces: &mut Vec<FaceId>,
    ) -> Result<[Axis2Placement; 3]> {
        let mut placements = [Axis2Placement::IDENTITY; 3];
        self.curve_sweep(
            a,
            brep,
            profiles,
            path,
            scale_reference,
            scale_curve,
            approx_tol,
            options,
            test_continuity,
            start_faces,
            side_faces,
            end_faces,
            Some(&mut placements),
        )?;
        Ok(placements)
    }

    /// `CreateCurveSweep` with the fork's optional `pOptPlacements` output.
    fn curve_sweep(
        &mut self,
        a: &mut impl PrimitiveAccess,
        brep: BrepId,
        profiles: &[Option<Curve>],
        path: &BSplineCurve,
        scale_reference: Option<&Curve>,
        scale_curve: Option<&BSplineCurve>,
        approx_tol: f64,
        options: SweepOptions,
        test_continuity: bool,
        start_faces: &mut Vec<FaceId>,
        side_faces: &mut Vec<FaceId>,
        end_faces: &mut Vec<FaceId>,
        mut opt_placements: Option<&mut [Axis2Placement; 3]>,
    ) -> Result<()> {
        self.init_entity_maps();
        side_faces.clear();
        if profiles.is_empty() {
            return Err(SolidError::primitive(OP, PrimitiveFailure::NoProfiles));
        }
        // SolidCraft fork (5d3939e): a scaled sweep's sections are no rigid images of the
        // profile.
        if opt_placements.is_some() && scale_curve.is_some() {
            return Err(SolidError::invalid_input(
                OP,
                "no placements of a scaled sweep",
            ));
        }
        let region = target(self, brep)?;
        let previous = a.kernel(brep)?.context.doing_boolean();
        a.kernel_mut(brep)?.context.set_doing_boolean(true);
        let result = (|| {
            let mut prepared = prepare_curve_sweep(
                a.kernel(brep)?,
                profiles,
                path,
                scale_reference,
                scale_curve,
                options,
                test_continuity,
            )?;
            let curves = core::mem::take(&mut prepared.profiles)
                .into_iter()
                .map(Curve::from)
                .collect();
            let composites = CompositeCurve::build_composites_from_curves(
                a.kernel(brep)?,
                curves,
                a.brep(brep)?.tolerance(),
                0.0,
            )?;
            // SolidCraft fork (5d3939e): where the sweep places the profile, in the space
            // it sweeps in (the same for every composite: they share the path and its
            // start frame).
            let mut placed = [Axis2Placement::IDENTITY; 3];
            // each composite's side faces (WR-404's caps)
            let mut groups = Vec::new();
            let mut closed_sections = options.cap_ends
                && !composites.composites.is_empty()
                && path_leaves_its_start(&prepared.path, a.brep(brep)?.tolerance())?;
            let tolerance = a.brep(brep)?.tolerance();
            let closed_path = path_returns_to_its_start(&prepared.path, tolerance)?;
            for (index, composite) in composites.composites.into_iter().enumerate() {
                let mut composite = join_collinear_lines(composite, tolerance)?;
                let profile = composite.make_composite_nurb()?;
                let want_placements = index == 0 && opt_placements.is_some();
                // (not upstream) an upright sweep's up direction, turned into the space the
                // path was turned into
                let up = options.up.map(|u| prepared.rotation.transform_vector(u));
                let (net, trace) = BSplineSurface::create_sweep_surface_traced(
                    &profile,
                    &prepared.path,
                    prepared.scale.as_ref(),
                    options.translational_sweep,
                    approx_tol,
                    want_placements.then_some(&mut placed),
                    up,
                )?;
                // not upstream (#2572): a path sweep without a scale keeps its definition. A path of
                // lines and circular arcs has its net built from the definition itself (exact to
                // rounding, its bound within the kernel's tolerance); any other keeps the fit and,
                // where the definition certifies it, the net's certified distance from it (the
                // error is the reason it has none, and the ledger keeps the kinds of wall that do not)
                let exact = match (&trace, prepared.scale.is_none()) {
                    (Some(trace), true) => ProceduralSweep::create_path_exact(
                        &profile,
                        &prepared.path,
                        trace.start_normal,
                    )
                    .ok()
                    .filter(|(exact, _)| exact.bound() <= ZONE_TOL_3D),
                    _ => None,
                };
                let definition_is_exact = exact.is_some();
                let (net, definition) = if let Some((exact, built)) = exact {
                    (built, Some(exact))
                } else {
                    let fitted = match (&trace, prepared.scale.is_none()) {
                        (Some(trace), true) => {
                            ProceduralSweep::create_path(&profile, &prepared.path, trace, &net).ok()
                        }
                        _ => None,
                    };
                    (net, fitted)
                };
                // Only a closed path is refused below: the piece-by-piece sweep that takes over
                // there is for closed paths. An open or fitted sweep keeps its previous result.
                let refuse_near_singular = closed_path && definition_is_exact;
                // Compare complete sections before the surface is split into faces.
                // A closed sweep's individual path pieces need not close on themselves.
                if closed_sections {
                    closed_sections = sweep_ends_coincide(
                        a.kernel(brep)?,
                        &net,
                        options.translational_sweep,
                        a.brep(brep)?.tolerance(),
                    )?;
                }
                // not upstream (tangency-labs/solidcraft#20501): a fitted wall without a
                // definition whose net alone doubles back (the profile's control points
                // reaching past a bend the profile stays inside) takes knots along the
                // profile: the same surface. A wall with a definition keeps the net its
                // bound was certified on.
                let net = if definition.is_none() {
                    refined_along_profile(a.kernel(brep)?, &net)?.unwrap_or(net)
                } else {
                    net
                };
                let mut surface = Surface::from(net);
                if let Some(definition) = definition {
                    surface.set_sweep_definition(definition);
                }
                // (a B-spline surface just made: never lazy)
                let domain = surface.natural_uv_domain_if_built();
                let mut made = Vec::new();
                // (kept to measure a piece the face builder drops, below)
                let whole = surface.clone();
                ignore_status(a.surface_faces(brep, surface, domain, &mut made))?;
                // not upstream: the face builder drops a piece of the wall with no width (a
                // profile curve running along the path) and makes the rest: the sweep would
                // lack that curve's wall, a sheet with no word of it, found by SCX's truth
                // catalogue. A dropped piece longer than the tolerance is refused.
                if dropped_piece_longer_than(a, brep, &whole, domain, &made, tolerance)? {
                    return Err(SolidError::invalid_input(
                        OP,
                        "a profile curve runs along the path: the wall it sweeps has no width",
                    ));
                }
                // a corner arc whose inner radius is inside the approximation tolerance
                // leaves a boundary close to a point. Surface test 5 refuses that, and moving
                // the straight walls onto the bend's centre changes the volume. Refuse here;
                // the exact piece sweep keeps the true offset.
                if refuse_near_singular {
                    let near = a.with_primitive_brep(brep, |k, model| {
                        boundary_only_approximately_singular(k, model, &made)
                    })?;
                    if near {
                        return Err(SolidError::sweep(OP, SweepFailure::SweptWallNearlySingular));
                    }
                }
                let first = side_faces.len();
                side_faces.extend(made);
                groups.push(first..side_faces.len());
            }
            // fork c8f6a31 (WR-662): SER(pBrep->Transform(..)) for both moves back.
            a.transform_primitive(brep, &prepared.rotation_back)?;
            let placement = if options.move_to_profile {
                &prepared.profile_back
            } else {
                &prepared.path_back
            };
            a.transform_primitive(brep, placement)?;
            // SolidCraft fork (5d3939e): the motions carrying the profile as given onto
            // its first, middle and last sections. A profile point went forward into the
            // sweep's space (to the origin, the path turned onto x, oriented with the path
            // when asked), the sweep placed it, and the result came back: each motion is
            // that chain, applied to the global system.
            if let Some(out) = opt_placements.as_deref_mut() {
                *out = profile_motions(&prepared, placement, &placed);
            }
            // not upstream (#2192, opt-in): a closed path whose end sections lie on its
            // start sections gets no caps; the stitch joins the ends instead
            let cap_ends = options.cap_ends && !closed_sections;
            if cap_ends {
                // not upstream (WR-404, #411)
                let (mut starts, mut ends) = sweep_end_curves(
                    &*a,
                    brep,
                    side_faces,
                    &groups,
                    options.translational_sweep,
                    approx_tol,
                )?;
                a.planar_faces(region, &mut starts, approx_tol, start_faces)?;
                a.planar_faces(region, &mut ends, approx_tol, end_faces)?;
            }
            // fork c8f6a31 (WR-662): SER(pBrep->StitchAndOrient()).
            a.stitch_and_orient(brep)?;
            Ok(())
        })();
        a.kernel_mut(brep)?.context.set_doing_boolean(previous);
        result
    }
}

/// The ends of segment `s` as it runs in its composite (its sense applied) when its curve is
/// a straight line: a non-rational degree-1 B-spline with two control points. `None` for any
/// other curve.
fn straight_segment(
    s: &crate::curve::composite_curve::CompositeCurveSegment,
) -> Result<Option<(Point3, Point3)>> {
    let crate::curve::curve::CurveKind::BSpline(b) = s.curve.kind() else {
        return Ok(None);
    };
    Ok(line_segment_ends(b)?.map(|(p, q)| if s.same_sense { (p, q) } else { (q, p) }))
}

/// The ends of `b` when it is a straight line: a non-rational degree-1 B-spline with two
/// control points. `None` for any other curve.
fn line_segment_ends(b: &BSplineCurve) -> Result<Option<(Point3, Point3)>> {
    if b.degree()? != 1 || b.is_rational()? {
        return Ok(None);
    }
    let [p, q] = b.control_points()? else {
        return Ok(None);
    };
    Ok(Some((
        Point3::new(p.x, p.y, p.z),
        Point3::new(q.x, q.y, q.z),
    )))
}

/// Whether the line from `start` to `end` passes within `tol` of every point of `joints`,
/// each lying strictly between the two ends along it: the polyline through them is that line
/// to `tol`, running one way.
fn joints_on_line(start: Point3, end: Point3, joints: &[Point3], tol: f64) -> bool {
    let d = end - start;
    let len2 = d.dot(d);
    if !(len2.is_finite() && len2 > 0.0) {
        return false;
    }
    joints.iter().all(|&j| {
        let along = (j - start).dot(d);
        let off = (j - start) - d * (along / len2);
        along > 0.0 && along < len2 && off.length() <= tol
    })
}

/// (not upstream, T-2272) `composite` with each run of consecutive straight segments that
/// lie on one line (every joint within `tol` of the line through the run's ends, the run
/// going one way) replaced by that one line segment. The joined profile
/// ([`CompositeCurve::make_composite_nurb`]) gives every segment one knot span whatever its
/// length, and the sweep makes a face only where the profile turns a corner, so a run of
/// collinear lines would be one face whose parameter speed jumps at every hidden knot: smooth
/// in space, creased in its own UV, and a trim crossing a crease is fitted with a near-kink.
/// One line has one span and no crease. The shape is the same to `tol` (the joints are the
/// polyline's only departure from the line). A run is not joined across a closed composite's
/// seam. The composite is returned as it was when nothing joins.
///
/// # Errors
///
/// Those of the segments' B-spline queries, the line construction and
/// [`CompositeCurve::with_curves`].
fn join_collinear_lines(composite: CompositeCurve, tol: f64) -> Result<CompositeCurve> {
    let segments = composite.segments();
    let mut straight = Vec::new();
    for s in segments {
        straight.push(straight_segment(s)?);
    }
    let mut curves = Vec::new();
    let mut senses = Vec::new();
    let mut gaps = Vec::new();
    let mut joined_any = false;
    let mut i = 0;
    while let Some(first) = segments.get(i) {
        if let Some((end, start, last)) = collinear_run(&straight, i, tol, false) {
            joined_any = true;
            let line = BSplineCurve::create_line_segment(composite.dim(), start, last)?;
            curves.push(Curve::from(line));
            senses.push(true);
            gaps.push(segments.get(end - 1).map_or(0.0, |s| s.gap_end));
            i = end;
            continue;
        }
        curves.push(first.curve.clone());
        senses.push(first.same_sense);
        gaps.push(first.gap_end);
        i += 1;
    }
    if !joined_any {
        return Ok(composite);
    }
    CompositeCurve::with_curves(
        composite.dim(),
        curves,
        composite.is_closed(),
        Some(&senses),
        Some(&gaps),
    )
}

/// The run of straight segments starting at `i` that lies on one line, given each segment's
/// ends as it runs (`None` for a segment that is not a straight line): each next segment
/// starting within `tol` of where the run ends, and both ends of every joint (where a segment
/// ends and where the next starts) within `tol` of the line through the run's ends, the run
/// going one way ([`joints_on_line`]). The polyline is then that line to `tol`: the distance to
/// a line is convex along each straight segment, so it is largest at the segments' ends. With
/// `legs_along`, every segment also runs along that line ([`legs_along_line`]), for a path,
/// whose direction turns the profile swept along it. `Some((end, start, last))` for a run of
/// two segments or more (the segments `i..end`, from `start` to `last`); `None` for a run of
/// one.
fn collinear_run(
    straight: &[Option<(Point3, Point3)>],
    i: usize,
    tol: f64,
    legs_along: bool,
) -> Option<(usize, Point3, Point3)> {
    let (start, mut last) = straight.get(i).copied().flatten()?;
    let mut end = i + 1;
    let mut joints = Vec::new();
    let mut legs = vec![(start, last)];
    while let Some(Some((next_start, next_end))) = straight.get(end).copied() {
        let mut trial = joints.clone();
        trial.push(last);
        trial.push(next_start);
        let mut trial_legs = legs.clone();
        trial_legs.push((next_start, next_end));
        if next_start.distance(last) > tol
            || !joints_on_line(start, next_end, &trial, tol)
            || (legs_along && !legs_along_line(start, next_end, &trial_legs, tol))
        {
            break;
        }
        joints = trial;
        legs = trial_legs;
        last = next_end;
        end += 1;
    }
    (end > i + 1).then_some((end, start, last))
}

/// Whether every leg `(p, q)` of `legs` runs along the line from `start` to `end`: the leg's
/// direction, carried the line's length, stays within `tol` of the line's,
/// `|(q - p) x (end - start)| <= tol |q - p|` (the line's length times the sine of the angle
/// between them). A short leg whose ends lie within `tol` of the line can still run across it;
/// a sweep along the joined line would then turn its profile by that angle less.
fn legs_along_line(start: Point3, end: Point3, legs: &[(Point3, Point3)], tol: f64) -> bool {
    let d = end - start;
    legs.iter().all(|&(p, q)| {
        let leg = q - p;
        let across = leg.cross(d).length();
        across.is_finite() && across <= tol * leg.length()
    })
}

/// (not upstream, #24492) The pieces of a sweep's path, end to end in order, with each run of
/// consecutive straight lines that lie on one line (as `join_collinear_lines` joins a
/// profile's) replaced by that one line. The curve sweep joins its path into one B-spline with
/// one knot span per piece ([`BSplineCurve::create_by_joining`]), so two collinear lines of
/// different lengths would sweep walls whose parameter speed jumps at the hidden knot between
/// them: smooth in space, creased in their own UV, and a trim crossing the crease is fitted with
/// a near-kink. One line has one span and no crease. The path is the same to `tol`, and so is
/// its direction along each line over the run's length ([`collinear_run`]). A straight piece is a non-rational
/// degree-1 B-spline with two control points; any other piece is kept as it is.
///
/// # Errors
///
/// [`SolidError::invalid_input`] for a `tol` that is not finite; those of the pieces' B-spline
/// queries and the line construction.
pub fn join_collinear_path_lines(pieces: &[BSplineCurve], tol: f64) -> Result<Vec<BSplineCurve>> {
    if !tol.is_finite() {
        return Err(SolidError::invalid_input(
            OP,
            "path join tolerance not finite",
        ));
    }
    let mut straight = Vec::new();
    for b in pieces {
        straight.push(line_segment_ends(b)?);
    }
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(piece) = pieces.get(i) {
        if let Some((end, start, last)) = collinear_run(&straight, i, tol, true) {
            out.push(BSplineCurve::create_line_segment(piece.dim(), start, last)?);
            i = end;
            continue;
        }
        out.push(piece.clone());
        i += 1;
    }
    Ok(out)
}

/// Whether the path's end point lies within `tol` of its start point.
fn path_returns_to_its_start(path: &BSplineCurve, tol: f64) -> Result<bool> {
    let (lo, hi) = path.nurb_ref()?.param_bounds();
    let start = path.evaluate_point(lo)?;
    let end = path.evaluate_point(hi)?;
    let distance = start.distance(end);
    Ok(distance.is_finite() && distance <= tol)
}

/// Whether a face of an exact path sweep fails surface test 5: a natural boundary is
/// approximately singular and not exactly singular (`assert_test_surface5`).
fn boundary_only_approximately_singular(
    k: &crate::kernel::Kernel,
    b: &Brep,
    faces: &[FaceId],
) -> Result<bool> {
    for &face in faces {
        let Some(surface) = crate::topology::face::p2::surface(b, face)? else {
            continue;
        };
        let sing = surface.get_singularities(k, false, false)?;
        if sing.approx_singular.wrapping_sub(sing.singular) != 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The rigid motions carrying the profile as given onto the sweep's sections placed
/// on `placed` (in the sweep's space), with `back_move` the move back from the path
/// (the SolidCraft fork's `pOptPlacements` of `CreateCurveSweep`, tangency-labs/smlib
/// 5d3939e): the global system carried forward (profile to the origin, path turned onto
/// x, oriented when asked), placed, and carried back.
fn profile_motions(
    prepared: &PreparedCurveSweep,
    back_move: &Axis2Placement,
    placed: &[Axis2Placement; 3],
) -> [Axis2Placement; 3] {
    let forward = |q: Vec3| {
        let a = prepared.profile_to_origin.transform_point(q);
        let b = prepared.rotation.transform_point(a);
        match &prepared.orientation {
            Some(orientation) => orientation.transform_point(b),
            None => b,
        }
    };
    let back = |q: Vec3| {
        let a = prepared.rotation_back.transform_point(q);
        back_move.transform_point(a)
    };
    let turned = |at: &Axis2Placement, v: Vec3| {
        let a = prepared.rotation.transform_vector(v);
        let b = match &prepared.orientation {
            Some(orientation) => orientation.transform_vector(a),
            None => a,
        };
        let c = at.transform_vector(b);
        let d = prepared.rotation_back.transform_vector(c);
        back_move.transform_vector(d)
    };
    placed.map(|at| {
        let origin = at.transform_point(forward(Vec3::ZERO));
        Axis2Placement::new(back(origin), turned(&at, Vec3::X), turned(&at, Vec3::Y))
    })
}

/// The 3D curves of one cap's loops, as `planar_faces` takes them.
type CapCurves = Vec<Option<Curve>>;

/// Which skins a loft through sections on parallel planes is built from, one per layer.
enum SkinPlan<S> {
    /// The chord-length skins already built, as upstream.
    ChordLength,
    /// These skins, built at the planes' distances (the parameters given).
    PlaneDistances(Vec<S>, Vec<f64>),
    /// Skins whose first and last ends, as asked, leave toward their neighbouring sections
    /// (`skinned_surface_with_chord_ends`): the ends whose cap planes some interior control
    /// row of a chord-length net lies behind.
    ChordEnds([bool; 2]),
}

/// The cap curves of a curve sweep (not upstream, WR-404, #411): the iso curves at the
/// sweep's start and end of each composite's side faces that reach them. A path that
/// is not G1 splits every swept surface into one face per piece, so upstream's first
/// and last `count` side faces are not the faces at the ends.
fn sweep_end_curves(
    a: &impl PrimitiveAccess,
    brep: BrepId,
    side_faces: &[FaceId],
    groups: &[core::ops::Range<usize>],
    translational: bool,
    approx_tol: f64,
) -> Result<(CapCurves, CapCurves)> {
    // the sweep runs along v for a translational sweep, else along u
    let direction = if translational {
        SurfParamType::V
    } else {
        SurfParamType::U
    };
    let mut starts = Vec::new();
    let mut ends = Vec::new();
    for group in groups {
        let mut spans = Vec::new();
        for &face in side_faces.get(group.clone()).unwrap_or_default() {
            let domain =
                side_surface(a, (brep, face))?.natural_uv_domain_with_nurb(a.kernel(brep)?)?;
            let span = if translational {
                (domain.min().y, domain.max().y)
            } else {
                (domain.min().x, domain.max().x)
            };
            spans.push((face, span));
        }
        let first = spans.iter().map(|(_, s)| s.0).fold(f64::INFINITY, f64::min);
        let last = spans
            .iter()
            .map(|(_, s)| s.1)
            .fold(f64::NEG_INFINITY, f64::max);
        let tol = EFF_ZERO_SQRT * (1.0 + first.abs().max(last.abs()));
        for &(face, (low, high)) in &spans {
            let surface = side_surface(a, (brep, face))?;
            for (at, keep, out) in [
                (low, low - first <= tol, &mut starts),
                (high, last - high <= tol, &mut ends),
            ] {
                if keep {
                    let curve = surface
                        .create_iso_parametric_curve(
                            a.kernel(brep)?,
                            direction,
                            at,
                            approx_tol / 10.0,
                            None,
                            false,
                        )?
                        .curve;
                    out.push(Some(curve));
                }
            }
        }
    }
    Ok((starts, ends))
}

/// Not upstream (WR-675): whether the path leaves the ball of radius `tol` about its
/// start, so that end sections lying on the start sections mean a path that goes
/// somewhere and comes back, not one shorter than the tolerance.
///
/// Yes needs a certificate: a point of the path whose distance from the start, less
/// both points' enclosed rounding ([`EnclosedNet::point`]), still exceeds `tol`. The
/// points tried are the Greville abscissae (each control point's parameter, so a path
/// whose control polygon goes round a loop is tried near every corner of the loop,
/// whatever its parameterisation) and the middle of every non-empty knot span. Without
/// such a point the answer is `false` and the sweep is capped, as upstream caps it: a
/// miss can only refuse a closed sweep as upstream does, never join one that stays
/// within the tolerance. A curve the enclosure does not cover (non-positive or mixed
/// weights, a malformed knot vector, non-finite values) also answers `false`.
///
/// A path that goes out and comes back the same way (out-and-back) also passes, as it
/// did under the retired flag: its end sections lie on its start sections and it leaves
/// its start.
fn path_leaves_its_start(path: &BSplineCurve, tol: f64) -> Result<bool> {
    use crate::nurbs::math::gamma;

    let nurb = path.nurb_ref()?;
    let Some(net) = EnclosedNet::new(nurb.cpts(), nurb.knots(), nurb.degree()) else {
        return Ok(false);
    };
    let (lo, hi) = nurb.param_bounds();
    let Some((start, start_radius)) = net.point(lo) else {
        return Ok(false);
    };
    for t in net.sample_parameters(lo, hi) {
        let Some((point, radius)) = net.point(t) else {
            continue;
        };
        // `Point3::distance` rounds within gamma(6) of the distance between the computed
        // points (three differences, three squares, two sums and a root); the factors
        // below also cover the comparison's own roundings.
        let distance = start.distance(point);
        let reach = distance * (1.0 - gamma(10));
        let needed = (tol + (start_radius + radius) * (1.0 + gamma(4))) * (1.0 + gamma(2));
        if reach.is_finite() && needed.is_finite() && reach > needed {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A NURBS curve's homogeneous control net, evaluated by de Boor's algorithm with a
/// bound on the rounding of every point (not upstream; for [`path_leaves_its_start`]).
struct EnclosedNet {
    /// `(w x, w y, w z, w)`, with `w = 1` and the coordinates as stored for a
    /// non-rational curve, `z = 0` for a planar one.
    points: Vec<[f64; 4]>,
    knots: Vec<f64>,
    degree: usize,
    /// `max_i |Q_i,c|` for each homogeneous coordinate `c`.
    largest: [f64; 4],
    /// `min_i w_i`, positive.
    least_weight: f64,
}

impl EnclosedNet {
    /// `None` for mixed rational and non-rational points, a non-positive or non-finite
    /// value, a knot vector whose length is not `n + p + 2`, or a degree so high that
    /// `gamma(11 p)` is not small.
    fn new(cpts: &[crate::nurbs::math::CPoint], knots: &[f64], degree: usize) -> Option<Self> {
        use crate::nurbs::math::{NOW, NOZ, UNIT};

        let rational = cpts.first()?.w != NOW;
        let mut points = Vec::new();
        let mut largest = [0.0_f64; 4];
        let mut least_weight = f64::INFINITY;
        for p in cpts {
            if (p.w != NOW) != rational {
                return None;
            }
            let w = if rational { p.w } else { 1.0 };
            let z = if p.z == NOZ { 0.0 } else { p.z };
            let q = [p.x, p.y, z, w];
            if q.iter().any(|v| !v.is_finite()) || w <= 0.0 {
                return None;
            }
            for (m, v) in largest.iter_mut().zip(q) {
                *m = m.max(v.abs());
            }
            least_weight = least_weight.min(w);
            points.push(q);
        }
        let expected = points.len().checked_add(degree)?.checked_add(1)?;
        #[allow(clippy::cast_precision_loss)]
        let small = (11.0 * degree as f64) * UNIT < 0.01;
        if knots.len() != expected || !small || knots.iter().any(|u| !u.is_finite()) {
            return None;
        }
        Some(Self {
            points,
            knots: knots.to_vec(),
            degree,
            largest,
            least_weight,
        })
    }

    /// The Greville abscissae and the middle of every non-empty knot span, kept within
    /// `[lo, hi]`.
    fn sample_parameters(&self, lo: f64, hi: f64) -> Vec<f64> {
        let p = self.degree;
        let mut out = Vec::new();
        for i in 0..self.points.len() {
            let window = self.knots.iter().skip(i + 1).take(p);
            #[allow(clippy::cast_precision_loss)]
            let t = if p == 0 {
                self.knots.get(i).copied().unwrap_or(lo)
            } else {
                window.sum::<f64>() / p as f64
            };
            out.push(t.max(lo).min(hi));
        }
        for pair in self.knots.windows(2) {
            if let [a, b] = *pair {
                if a < b && a >= lo && b <= hi {
                    out.push((0.5 * a + 0.5 * b).max(lo).min(hi));
                }
            }
        }
        out
    }

    /// The point at `t` and a bound on the Euclidean length of its rounding error, or
    /// `None` when `t` lies in no non-empty span or a value is not finite.
    ///
    /// Bound. Each de Boor level forms `fl(fl(b a) + fl(alpha c))` per coordinate, with
    /// `alpha = fl(fl(t - u_i) / fl(u_j - u_i))` in `[0, 1]` before rounding and
    /// `b = fl(1 - alpha)`. Against the exact combination `(1 - alpha) a + alpha c` of
    /// the same computed inputs, the error is at most `(gamma(3) (1 + gamma(3)) +
    /// gamma(5)) M <= gamma(11) M` (Higham's `gamma` algebra), where `M` bounds the
    /// inputs. The exact combination of perturbed inputs carries their error unscaled
    /// (`alpha` is a convex weight), and exact values stay within `M_c = max_i |Q_i,c|`
    /// (convex combinations). So after `r` levels the error `E_r <= E_(r-1) (1 +
    /// gamma(11)) + gamma(11) M_c`, and `E_p <= ((1 + gamma(11))^p - 1) M_c <=
    /// gamma(11 p) M_c` per homogeneous coordinate.
    ///
    /// The Euclidean coordinate is `x = X / W` with `W >= w_min` and `|x| <= M_c / w_min`
    /// (partition of unity), so `|fl(X^ / W^) - x| <= (E_c + |x| E_W) / (W^ - E_W) +
    /// u |x^|`. The denominator is taken low by `1 - gamma(2)`, the bound's own at most
    /// fifteen roundings are covered by `1 + gamma(16)`, and the three coordinates'
    /// bounds are summed (the sum exceeds the Euclidean length), times `1 + gamma(2)`.
    fn point(&self, t: f64) -> Option<(Point3, f64)> {
        use crate::nurbs::math::{gamma, UNIT};

        let p = self.degree;
        let n = self.points.len().checked_sub(1)?;
        let knot = |i: usize| self.knots.get(i).copied();
        // the span `k` in `p..=n` with `u_k <= t < u_(k+1)`, or the last non-empty one
        // when `t` is its end
        let mut span = None;
        let mut last = None;
        for k in p..=n {
            let (a, b) = (knot(k)?, knot(k + 1)?);
            if a < b {
                if a <= t && t < b {
                    span = Some(k);
                    break;
                }
                last = Some((k, b));
            }
        }
        let k = match (span, last) {
            (Some(k), _) => k,
            (None, Some((k, end))) if t == end => k,
            _ => return None,
        };
        let mut d: Vec<[f64; 4]> = self.points.get(k - p..=k)?.to_vec();
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = j + k - p;
                let alpha = (t - knot(i)?) / (knot(i + p + 1 - r)? - knot(i)?);
                let one_minus = 1.0 - alpha;
                let previous = *d.get(j - 1)?;
                let current = d.get_mut(j)?;
                for (c, a) in current.iter_mut().zip(previous) {
                    *c = one_minus * a + alpha * *c;
                }
            }
        }
        let [x, y, z, w] = *d.get(p)?;
        let g = gamma(11 * p);
        let [mx, my, mz, mw] = self.largest;
        let error_w = g * mw;
        let low = (w - error_w) * (1.0 - gamma(2));
        if low.is_nan() || low <= 0.0 {
            return None;
        }
        let point = Point3::new(x / w, y / w, z / w);
        let coordinate = |m: f64, v: f64| {
            ((g * m + (m / self.least_weight) * error_w) / low + UNIT * v.abs()) * (1.0 + gamma(16))
        };
        let radius = (coordinate(mx, point.x) + coordinate(my, point.y) + coordinate(mz, point.z))
            * (1.0 + gamma(2));
        let finite = [point.x, point.y, point.z, radius]
            .iter()
            .all(|v| v.is_finite());
        finite.then_some((point, radius))
    }
}

/// Whether a complete swept surface's terminal sections coincide within the B-rep's
/// tolerance. Run before partitioning the surface into faces: a split face may span only
/// one path piece even when the complete sweep closes (WR-675).
fn sweep_ends_coincide(
    k: &crate::kernel::Kernel,
    surface: &BSplineSurface,
    translational: bool,
    tol: f64,
) -> Result<bool> {
    use crate::nurbs::b_spline_surface::p2::IsoCurveOptions;
    use crate::nurbs::math::gamma;

    let domain = surface.natural_uv_domain();
    let (direction, interval) = if translational {
        (SurfParamType::V, domain.v_interval())
    } else {
        (SurfParamType::U, domain.u_interval())
    };
    let start = surface
        .create_iso_parametric_curve(k, direction, interval.min(), IsoCurveOptions::default())?
        .curve
        .canonical()?;
    let end = surface
        .create_iso_parametric_curve(k, direction, interval.max(), IsoCurveOptions::default())?
        .curve
        .canonical()?;
    // With the same rational basis, the largest control-point gap bounds the
    // section gap. Proportional weights describe that same basis; bound any
    // rounding difference in their ratios as well.
    if start.degree != end.degree
        || start.knots != end.knots
        || start.knot_multiplicities != end.knot_multiplicities
        || start.weights.len() != end.weights.len()
        || start
            .weights
            .iter()
            .chain(&end.weights)
            .any(|w| !w.is_finite() || *w <= 0.0)
        || start.control_points.is_empty()
        || start.control_points.len() != end.control_points.len()
    {
        return Ok(false);
    }
    let Some(anchor) = end.control_points.first() else {
        return Ok(false);
    };
    let mut gap_bound = 0.0_f64;
    let mut radius = 0.0_f64;
    for (a, b) in start.control_points.iter().zip(&end.control_points) {
        let gap = a.distance(*b);
        let reach = anchor.distance(*b);
        if !gap.is_finite() || !reach.is_finite() {
            return Ok(false);
        }
        gap_bound = gap_bound.max(gap);
        radius = radius.max(reach);
    }
    let mut ratio_min = 1.0_f64;
    let mut ratio_max = 1.0_f64;
    if !start.weights.is_empty() {
        ratio_min = f64::INFINITY;
        ratio_max = 0.0;
        for (a, b) in start.weights.iter().zip(&end.weights) {
            let ratio = b / a;
            if !ratio.is_finite() || ratio <= 0.0 {
                return Ok(false);
            }
            ratio_min = ratio_min.min(ratio);
            ratio_max = ratio_max.max(ratio);
        }
    }
    // R_end[i] = R_start[i] * ratio[i] / sum(R_start * ratio).
    // Thus sum |R_end - R_start| <= (ratio_max - ratio_min) / ratio_min.
    // Subtracting an anchor makes the bound independent of world coordinates.
    // Every bound includes its rounding: each computed ratio is within a factor
    // (1 +- gamma(1)) of the exact one, so the exact ratios lie in [lo, hi] below,
    // and two ratios that round to the same value still leave a weight gap. Each
    // distance carries at most gamma(4) relative error, and the subtraction,
    // division, product and sum here at most gamma(4) more: the computed bound
    // times (1 + gamma(8)) encloses the exact one.
    let lo = ratio_min * (1.0 - gamma(1));
    let hi = ratio_max * (1.0 + gamma(1));
    let weight_gap = (hi - lo) / lo;
    let bound = (gap_bound + radius * weight_gap) * (1.0 + gamma(8));
    Ok(bound.is_finite() && bound <= tol)
}

/// How many times [`refined_across_sections`] halves every span at most. Three halvings of a
/// span bound the extra control points; the check still judges the refined skin without
/// any tolerance adjusted, as `refine_control_net` in `sweep/skin_planar_g1.rs` does for the
/// planar G1 skin.
const REFINE_ACROSS_SECTIONS: usize = 3;

/// `surface`, a layer's skin (its sections U isoparameters), with a knot at the middle of
/// every span across the sections, up to [`REFINE_ACROSS_SECTIONS`] times, while one of its
/// control lines across the sections or one of its interior control rows along them turns
/// back on itself ([`net_turns_back`]); `None` where none does, or for a ruled skin, whose
/// net is the skin. The chord-length parameters follow the sections' outer points: where the
/// sections widen by a jump, a line of control points straight along the loft (a point every
/// section has) can step past the next and back, though the skin runs on, and the check
/// refuses the net (#11759). Between sections of crossing shapes (an upright ellipse, a flat
/// slot, another upright ellipse) an interior row, which the interpolation makes of the
/// sections with weights of both signs, can turn back where no section and no row of the
/// surface does (tangency-labs/solidcore#3457). Knot insertion keeps the surface and brings
/// the net to it, as the planar G1 skin refines its own along the sections.
fn refined_across_sections(
    k: &crate::kernel::Kernel,
    surface: &BSplineSurface,
) -> Result<Option<BSplineSurface>> {
    if surface.degree(SurfParamType::U) < 2 {
        return Ok(None);
    }
    let mut refined: Option<BSplineSurface> = None;
    for _ in 0..REFINE_ACROSS_SECTIONS {
        let current = refined.as_ref().unwrap_or(surface);
        if !net_turns_back(k, current)? {
            break;
        }
        refined = Some(with_spans_halved(current, SurfParamType::U)?);
    }
    Ok(refined)
}

/// `surface` with a knot inserted at the middle of every knot span in `direction`: the same
/// surface, its control net nearer to it.
fn with_spans_halved(surface: &BSplineSurface, direction: SurfParamType) -> Result<BSplineSurface> {
    let (knots, _) = surface.knots(direction, None)?;
    let midpoints: Vec<f64> = knots
        .iter()
        .zip(knots.iter().skip(1))
        .filter_map(|(&a, &b)| {
            let mid = a + (b - a) * 0.5;
            (a < mid && mid < b).then_some(mid)
        })
        .collect();
    let mut next = surface.clone();
    next.insert_knots(direction, &midpoints)?;
    Ok(next)
}

/// How many times [`refined_along_profile`] halves every span at most.
const REFINE_ALONG_PROFILE: usize = 3;

/// `net`, a fitted sweep wall (its sections V curves, the sweep running in U), with a knot at
/// the middle of every span along the profile, up to [`REFINE_ALONG_PROFILE`] times, while it
/// fails test #5 of the check ([`fails_net_fold_test`]: its control net doubles back on
/// itself); `None` for a net that passes as it is, and for one that still fails after the
/// last halving, which stays as it was made.
///
/// The test reads the net, and a profile's control points lie off the profile: a circle of
/// radius `r`, a rational quadratic of four arcs, has its corner points at `r sqrt(2)` from
/// its centre. Along a path whose bend is tighter than that but wider than `r` the tube does
/// not fold, yet the row of a corner point, carried round the inside of the bend, steps back,
/// and the check refused a valid wall (tangency-labs/solidcraft#20501). Knot insertion keeps
/// the surface and brings the net to it: after `k` halvings the circle's corner points lie at
/// `r / cos(pi / 2^(k + 2))`, that is 1.082 `r`, 1.020 `r` and 1.005 `r`. Nothing is refitted
/// and no tolerance changes. A wall that folds through itself (the profile reaching past the
/// bend) folds in every net, fails after the last halving too, and is refused as before, with
/// the net it had.
fn refined_along_profile(
    k: &crate::kernel::Kernel,
    net: &BSplineSurface,
) -> Result<Option<BSplineSurface>> {
    let mut refined: Option<BSplineSurface> = None;
    for _ in 0..REFINE_ALONG_PROFILE {
        let current = refined.as_ref().unwrap_or(net);
        if !fails_net_fold_test(k, &Surface::from(current.clone()))? {
            return Ok(refined);
        }
        refined = Some(with_spans_halved(current, SurfParamType::V)?);
    }
    match refined {
        Some(last) if !fails_net_fold_test(k, &Surface::from(last.clone()))? => Ok(Some(last)),
        _ => Ok(None),
    }
}

/// Whether a control line of `surface` across the sections (U, one for each V index), or an
/// interior control row along them (V, one for each U index but the first and the last) of a
/// piece its faces are made of, turns back on itself as test #5 of the check reads a net
/// ([`grid_has_non_monotonic_points_to_rounding`]). Each line is read as both columns of a
/// grid two points wide, and each row as both rows of a grid two rows deep: the grid's other
/// lines are pairs of equal points with no step, so only the line's own turns count.
///
/// The check reads each face's net, and the faces of a skin are its pieces between the V
/// knots where it is at most G1 (`create_faces_from_surface`), so the rows are read piece by
/// piece, split there as the faces are: a row that turns back only where two faces meet (a
/// section with a cusp at a joint) is one the check accepts, and stays unrefined. Each piece's
/// rows are read as open; a turn across the seam of a face closed along the sections is not
/// read. The first and last rows are the end sections' curves, which knots across the
/// sections leave as they are.
fn net_turns_back(k: &crate::kernel::Kernel, surface: &BSplineSurface) -> Result<bool> {
    use crate::geom::extent1d::Extent1d;
    use crate::geom::geom_utility::p2::ContinuityType;

    let net = surface.control_point_net()?;
    let at = |u: usize, v: usize| net.points.get(u.checked_mul(net.v_count)?.checked_add(v)?);
    for v in 0..net.v_count {
        let line: Vec<Point3> = (0..net.u_count)
            .filter_map(|u| at(u, v))
            .flat_map(|&p| [p, p])
            .collect();
        if grid_has_non_monotonic_points_to_rounding(&line, 2, false, false)? {
            return Ok(true);
        }
    }
    let (_, v_knots) = Surface::from(surface.clone()).find_knots_by_max_continuity(
        k,
        ContinuityType::G1,
        false,
    )?;
    let mut pieces = Vec::new();
    let mut rest = surface.clone();
    for v in v_knots {
        let (knots, _) = rest.knots(SurfParamType::V, None)?;
        let (Some(&lo), Some(&hi)) = (knots.first(), knots.last()) else {
            break;
        };
        if Extent1d::from_min_max(lo, hi)
            .is_value_on_boundary(v, EFF_ZERO_SQRT)
            .0
        {
            continue;
        }
        let (below, above) = rest.split_at(v, SurfParamType::V)?;
        pieces.push(below);
        rest = above;
    }
    pieces.push(rest);
    for piece in &pieces {
        let net = piece.control_point_net()?;
        for u in 1..net.u_count.saturating_sub(1) {
            let row: Vec<Point3> = (0..net.v_count)
                .filter_map(|v| net.points.get(u.checked_mul(net.v_count)?.checked_add(v)?))
                .copied()
                .collect();
            let rows = [row.as_slice(), row.as_slice()].concat();
            if grid_has_non_monotonic_points_to_rounding(&rows, net.v_count, false, false)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Each of `faces`' V interval: its surface's natural domain across the sections
/// (`None` when one cannot be read; the trace then reports it, the skin is unchanged).
fn face_v_intervals(
    a: &impl PrimitiveAccess,
    brep: BrepId,
    faces: &[FaceId],
) -> Option<Vec<(FaceId, f64, f64)>> {
    let k = a.kernel(brep).ok()?;
    let b = a.brep(brep).ok()?;
    let mut out = Vec::new();
    for &f in faces {
        let surface = crate::topology::face::p2::surface(b, f).ok()??;
        let domain = surface.natural_uv_domain_with_nurb(k).ok()?;
        out.push((f, domain.min().y, domain.max().y));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::line::Line;
    use crate::geom::extent1d::Extent1d;
    use crate::kernel::Kernel;

    /// #34056: an error met after a closed skin was shown to run through itself is the loft's
    /// answer, with its cause: the skin it was to replace is not built. An open loft keeps its
    /// skins as before (#38194), but for the errors that are never dropped.
    #[test]
    fn an_error_making_a_closed_wall_again_is_passed_on() {
        let cause = SweepFailure::LoftClosedWeights;
        let e = walls_failed(SolidError::sweep("t", cause), true).unwrap_err();
        assert_eq!(e.sweep_failure(), Some(&cause));
        assert!(walls_failed(SolidError::sweep("t", cause), false).is_ok());
        let unported = SolidError::unported("t", "t");
        assert!(unported.is_unported_or_cancelled());
        assert!(walls_failed(unported, false).is_err());
    }

    #[test]
    fn affine_sections_need_one_span_but_an_interior_bow_needs_its_rows() {
        let k = Kernel::default();
        for (count, taper, bow) in [
            (4, 0.0, 0.0),
            (5, 0.0, 0.0),
            (16, 0.0, 0.0),
            (50, 0.0, 0.0),
            (50, 2.0, 0.0),
            (50, 2.0, 1e-6),
        ] {
            let curves: Vec<_> = (0..count)
                .map(|i| {
                    let t = f64::from(i) / f64::from(count - 1);
                    let y = -18.0 + 8.0 * t;
                    let z = 120.0 * t;
                    let change = if i == count / 2 { bow } else { 0.0 };
                    canonical(
                        2,
                        &[
                            Vec3::new(-20.0, y, z),
                            Vec3::new(0.0, y + 4.0 + taper * t + change, z),
                            Vec3::new(20.0, y, z),
                        ],
                        &[3, 3],
                        &[0.0, 1.0],
                        None,
                    )
                })
                .collect();
            let mut surface = BSplineSurface::create_skinned_surface(
                &k,
                &curves,
                SkinnedSurfaceOptions {
                    degree: 3,
                    ..Default::default()
                },
            )
            .unwrap();
            let before = surface.control_point_net().unwrap();
            reduce_affine_skin(&mut surface).unwrap();
            let after = surface.control_point_net().unwrap();
            if bow == 0.0 && count > 4 {
                assert_eq!(after.u_count, 2);
                assert_eq!(after.v_count, 3);
                assert_eq!(after.points[..3], before.points[..3]);
                assert_eq!(after.points[3..], before.points[before.points.len() - 3..]);
            } else {
                assert_eq!(after.points, before.points);
            }
        }
    }

    #[test]
    fn a_taper_to_a_rotated_tip_can_be_ruled_but_a_steady_twist_is_not() {
        use crate::math::det;
        let k = Kernel::default();
        let angle = 5.0_f64.to_radians();
        for twist in [false, true] {
            let curves: Vec<_> = (0..50)
                .map(|i| {
                    let t = f64::from(i) / 49.0;
                    let (c, s) = if twist {
                        let scale = 1.4 - t;
                        (scale * det::cos(angle * t), scale * det::sin(angle * t))
                    } else {
                        (
                            1.4 * (1.0 - t) + 0.4 * t * det::cos(angle),
                            0.4 * t * det::sin(angle),
                        )
                    };
                    let points = [(-20.0, 0.0), (0.0, 4.0), (20.0, 0.0)].map(|(x, y)| {
                        Vec3::new(c * x - s * y, -18.0 + 8.0 * t + s * x + c * y, 120.0 * t)
                    });
                    canonical(2, &points, &[3, 3], &[0.0, 1.0], None)
                })
                .collect();
            let mut surface = BSplineSurface::create_skinned_surface(
                &k,
                &curves,
                SkinnedSurfaceOptions {
                    degree: 3,
                    ..Default::default()
                },
            )
            .unwrap();
            let original = surface.control_point_net().unwrap();
            reduce_affine_skin(&mut surface).unwrap();
            let net = surface.control_point_net().unwrap();
            if twist {
                assert_eq!(net.points, original.points);
            } else {
                assert_eq!(net.u_count, 2);
            }
        }
    }

    fn canonical(
        degree: usize,
        points: &[Vec3],
        multiplicities: &[usize],
        knots: &[f64],
        weights: Option<&[f64]>,
    ) -> BSplineCurve {
        use crate::nurbs::b_spline_curve::{BSplineCurveForm, CanonicalData, KnotType};
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree,
            control_points: points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: multiplicities,
            knots,
            knot_type: KnotType::Unspecified,
            weights,
            trim: None,
        })
        .unwrap()
    }

    /// The near-singular refusal is for a closed path only: a path returns to its start
    /// when its end point lies within the tolerance of its start point, and an open path
    /// (a line, an arc, a loop with a gap) does not.
    #[test]
    fn a_path_returns_to_its_start_only_when_it_closes() {
        let tol = 1e-6;
        let square = |gap: f64| {
            let points = [
                Vec3::ZERO,
                Vec3::new(10.0, 0.0, 0.0),
                Vec3::new(10.0, 10.0, 0.0),
                Vec3::new(0.0, 10.0, 0.0),
                Vec3::new(0.0, gap, 0.0),
            ];
            canonical(
                1,
                &points,
                &[2, 1, 1, 1, 2],
                &[0.0, 0.25, 0.5, 0.75, 1.0],
                None,
            )
        };
        assert!(path_returns_to_its_start(&square(0.0), tol).unwrap());
        assert!(path_returns_to_its_start(&square(1e-7), tol).unwrap());
        assert!(!path_returns_to_its_start(&square(1e-3), tol).unwrap());
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let points = [
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        ];
        let arc = canonical(
            2,
            &points,
            &[3, 3],
            &[0.0, 1.0],
            Some(&[1.0, half, 1.0][..]),
        );
        assert!(!path_returns_to_its_start(&arc, tol).unwrap());
    }

    /// A review case on #17100: a closed path whose parameter dwells near its start. The
    /// square loop of side `10 s` spends 90% of its parameter on its first `1e-9 s`, so
    /// the quarter, half and three-quarter points all lie within the tolerance of the
    /// start. The Greville points (the polyline's corners) still certify that it leaves.
    /// Scaled until the whole loop fits inside the tolerance, no point certifies it.
    #[test]
    fn a_loop_that_dwells_near_its_start_still_leaves_it() {
        let tol = 1e-6;
        let loop_of = |s: f64| {
            let points = [
                Vec3::ZERO,
                Vec3::new(1e-9 * s, 0.0, 0.0),
                Vec3::new(10.0 * s, 0.0, 0.0),
                Vec3::new(10.0 * s, 10.0 * s, 0.0),
                Vec3::new(0.0, 10.0 * s, 0.0),
                Vec3::ZERO,
            ];
            canonical(
                1,
                &points,
                &[2, 1, 1, 1, 1, 2],
                &[0.0, 0.9, 0.92, 0.94, 0.96, 1.0],
                None,
            )
        };
        let path = loop_of(1.0);
        let start = path.evaluate_point(0.0).unwrap();
        for t in [0.25, 0.5, 0.75] {
            assert!(start.distance(path.evaluate_point(t).unwrap()) < tol);
        }
        assert!(path_leaves_its_start(&path, tol).unwrap());
        assert!(!path_leaves_its_start(&loop_of(1e-8), tol).unwrap());
    }

    /// A rational quarter circle of radius `r` about a far centre: the enclosure counts
    /// the weights and the division. Radius 1 at 1e12 from the origin still leaves a
    /// ball of 1e-6 (the enclosed rounding there is about 1e-2); radius 1e-8 near the origin
    /// stays inside it.
    #[test]
    fn a_rational_arc_leaves_its_start_by_its_radius() {
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let arc = |centre: Vec3, r: f64| {
            let points = [
                centre + Vec3::new(r, 0.0, 0.0),
                centre + Vec3::new(r, r, 0.0),
                centre + Vec3::new(0.0, r, 0.0),
            ];
            canonical(
                2,
                &points,
                &[3, 3],
                &[0.0, 1.0],
                Some(&[1.0, half, 1.0][..]),
            )
        };
        assert!(path_leaves_its_start(&arc(Vec3::new(1e12, 0.0, 0.0), 1.0), 1e-6).unwrap());
        assert!(path_leaves_its_start(&arc(Vec3::new(1.0, 2.0, 3.0), 1.0), 1e-6).unwrap());
        assert!(!path_leaves_its_start(&arc(Vec3::new(1.0, 2.0, 3.0), 1e-8), 1e-6).unwrap());
    }

    #[test]
    fn closed_sections_allow_proportional_rational_weights() {
        use crate::nurbs::b_spline_curve::p1::KnotType;
        use crate::nurbs::b_spline_surface::p1::{BSplineSurfaceForm, CanonicalSurfaceData};

        let k = Kernel::default();
        let mut points = [Vec3::ZERO, Vec3::Y, Vec3::Z, Vec3::ZERO, Vec3::Y, Vec3::Z];
        for expected in [true, false] {
            if !expected {
                points[4] += 0.1 * Vec3::X;
            }
            let surface = BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 1,
                v_degree: 2,
                control_points: &points,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &[2, 2],
                v_multiplicities: &[3, 3],
                u_knots: &[0.0, 1.0],
                v_knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: Some(&[1.0, 0.5, 1.0, 2.0, 1.0, 2.0]),
                uv_domain: None,
            })
            .unwrap();
            assert_eq!(
                sweep_ends_coincide(&k, &surface, false, 1e-6).unwrap(),
                expected
            );
        }
        // Equal control points far from the anchor whose weight ratios both round to 3:
        // the exact bases differ, and the sections lie about 1.85e-7 apart midway.
        let far = 1e10 * Vec3::X;
        let points = [Vec3::ZERO, far, Vec3::ZERO, far];
        let surface = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 1,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[2, 2],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0, 1.0 + f64::EPSILON, 3.0, 3.0 + 2.0 * f64::EPSILON]),
            uv_domain: None,
        })
        .unwrap();
        assert!(!sweep_ends_coincide(&k, &surface, false, 1e-8).unwrap());
    }

    // An imported line may have last-bit differences between its analytic data
    // and cached NURB. Virtual evaluations must continue to use the analytic data.
    fn imported_line(point: Vec3, vector: Vec3, scale: f64) -> Curve {
        let cached_point = Vec3::new(f64::from_bits(point.x.to_bits() + 2), point.y, point.z);
        let base =
            BSplineCurve::create_line_segment(3, cached_point, cached_point + scale * vector)
                .unwrap();
        Curve::from(Line::from_parts(
            base,
            point,
            vector,
            Extent1d::from_min_max(0.0, 1.0),
            scale,
            false,
        ))
    }

    #[test]
    fn swung_builder_materializes_lazy_line_nurbs() -> Result<()> {
        let kernel = Kernel::default();
        let p0 = Vec3::new(1.0, 0.0, 0.0);
        let p1 = Vec3::new(1.0, 0.0, 1.0);
        let t0 = Vec3::new(2.0, -1.0, 0.0);
        let t1 = Vec3::new(2.0, 1.0, 0.0);
        let profile = Line::create_line_segment(3, p0, p1, None)?;
        let path = Line::create_line_segment(3, t0, t1, None)?;
        let expected = Surface::from(BSplineSurface::create_swung_surface(
            profile.base(),
            path.base(),
            0.5,
        )?);
        let lazy_profile = Line::from_points(p0, p1, 3);
        let lazy_path = Line::from_points(t0, t1, 3);
        assert!(lazy_profile.base().gw_nurb().is_none());
        assert!(lazy_path.base().gw_nurb().is_none());
        // Each input must reach its own virtual MakeNurb, including when both
        // caches are empty. The old base copies fail before building a surface.
        for (profile, path) in [
            (lazy_profile.clone(), path.clone()),
            (profile, lazy_path.clone()),
            (lazy_profile, lazy_path),
        ] {
            let surface = Surface::from(swung_surface(
                &kernel,
                &Curve::from(path),
                &Curve::from(profile),
                0.5,
            )?);
            let domain = surface.natural_uv_domain_if_built();
            assert_eq!(domain, expected.natural_uv_domain_if_built());
            for i in 0..=4 {
                for j in 0..=4 {
                    let uv = domain.evaluate(f64::from(i) / 4.0, f64::from(j) / 4.0);
                    assert_eq!(
                        surface.evaluate_point(&Kernel::default(), uv)?,
                        expected.evaluate_point(&Kernel::default(), uv)?,
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn swung_builder_keeps_an_existing_cached_nurb() -> Result<()> {
        let kernel = Kernel::default();
        let profile = imported_line(Vec3::new(2.0, 0.0, 0.0), Vec3::Z, 1.0);
        let path = Curve::from(Line::from_points(Vec3::X, Vec3::X + Vec3::Y, 3));
        let surface = Surface::from(swung_surface(&kernel, &path, &profile, 1.0)?);
        let uv = surface.natural_uv_domain_if_built().min();
        let point = surface.evaluate_point(&kernel, uv)?;
        // Surface construction uses the existing NURB, even though scale
        // initialization above must use the original analytic evaluations.
        assert_eq!(point.x, f64::from_bits(2.0_f64.to_bits() + 2));
        assert_ne!(point.x, 2.0);
        Ok(())
    }

    #[test]
    fn swung_scale_keeps_analytic_profile_when_no_plane_intersection_exists() {
        let kernel = Kernel::default();
        let path = Curve::from(BSplineCurve::create_line_segment(3, Vec3::ZERO, Vec3::X).unwrap());
        let profile = imported_line(Vec3::new(2.0, 2.0, 0.0), Vec3::Z, 1.0);
        assert_eq!(
            swung_curve_scale(&kernel, &path, &profile, 1e-5).unwrap(),
            0.5
        );
        let sliced = Curve::from(super::super::geometry::bspline(&profile).unwrap());
        assert_ne!(
            swung_curve_scale(&kernel, &path, &sliced, 1e-5).unwrap(),
            0.5
        );
    }

    #[test]
    fn swung_scale_keeps_analytic_path_after_plane_intersection() {
        let kernel = Kernel::default();
        let path = imported_line(Vec3::new(2.0, -1.0, 0.0), Vec3::Y, 2.0);
        let profile =
            Curve::from(BSplineCurve::create_line_segment(3, Vec3::X, Vec3::X + Vec3::Z).unwrap());
        assert_eq!(
            swung_curve_scale(&kernel, &path, &profile, 1e-5).unwrap(),
            0.5
        );
        let sliced = Curve::from(super::super::geometry::bspline(&path).unwrap());
        assert_ne!(
            swung_curve_scale(&kernel, &sliced, &profile, 1e-5).unwrap(),
            0.5
        );
    }

    fn path_line(a: [f64; 3], b: [f64; 3]) -> BSplineCurve {
        BSplineCurve::create_line_segment(
            3,
            Vec3::new(a[0], a[1], a[2]),
            Vec3::new(b[0], b[1], b[2]),
        )
        .unwrap()
    }

    /// The ends of each piece of `pieces`; `None` for a piece that is no straight line.
    fn ends(pieces: &[BSplineCurve]) -> Vec<Option<(Point3, Point3)>> {
        pieces
            .iter()
            .map(|b| line_segment_ends(b).unwrap())
            .collect()
    }

    /// #24492: a path's 1 mm and 3 mm lines in a row along x become the one 4 mm line, and the
    /// quadratic after them is kept as it is.
    #[test]
    fn a_path_s_collinear_lines_join_into_one_line() {
        let quadratic = canonical(
            2,
            &[
                Vec3::new(4.0, 0.0, 0.0),
                Vec3::new(5.0, 0.0, 0.0),
                Vec3::new(6.0, 1.0, 0.0),
            ],
            &[3, 3],
            &[0.0, 1.0],
            None,
        );
        let pieces = vec![
            path_line([0.0; 3], [1.0, 0.0, 0.0]),
            path_line([1.0, 0.0, 0.0], [4.0, 0.0, 0.0]),
            quadratic,
        ];
        let out = join_collinear_path_lines(&pieces, 1e-5).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(
            ends(&out)[0],
            Some((Vec3::new(0.0, 0.0, 0.0), Vec3::new(4.0, 0.0, 0.0)))
        );
        assert_eq!(out[1].degree().unwrap(), 2);
    }

    /// Lines that do not make one line stay apart: a path doubling back along its line, a joint
    /// 2e-5 off the line through the run's ends (over the tolerance 1e-5), a next line starting
    /// 9e-6 from the joint but 1.5e-5 off that line, and a rational degree-1 line (no straight
    /// piece by its form). A joint 2e-6 off the line joins: its lines' directions, carried the
    /// run's 3 mm, stay 6e-6 and 3e-6 off the line's.
    #[test]
    fn a_path_s_lines_that_are_not_one_line_stay_apart() {
        let tol = 1e-5;
        let kept = |pieces: Vec<BSplineCurve>| {
            let before = ends(&pieces);
            let out = join_collinear_path_lines(&pieces, tol).unwrap();
            assert_eq!(ends(&out), before);
        };
        kept(vec![
            path_line([0.0; 3], [2.0, 0.0, 0.0]),
            path_line([2.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        ]);
        kept(vec![
            path_line([0.0; 3], [1.0, 2e-5, 0.0]),
            path_line([1.0, 2e-5, 0.0], [3.0, 0.0, 0.0]),
        ]);
        kept(vec![
            path_line([0.0; 3], [1.0, 6e-6, 0.0]),
            path_line([1.0, 1.5e-5, 0.0], [3.0, 0.0, 0.0]),
        ]);
        let rational = canonical(
            1,
            &[Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)],
            &[2, 2],
            &[0.0, 1.0],
            Some(&[1.0, 2.0]),
        );
        let out = join_collinear_path_lines(
            &[rational, path_line([1.0, 0.0, 0.0], [3.0, 0.0, 0.0])],
            tol,
        )
        .unwrap();
        assert_eq!(out.len(), 2);
        let joined = join_collinear_path_lines(
            &[
                path_line([0.0; 3], [1.0, 2e-6, 0.0]),
                path_line([1.0, 2e-6, 0.0], [3.0, 0.0, 0.0]),
            ],
            tol,
        )
        .unwrap();
        assert_eq!(
            ends(&joined),
            vec![Some((Vec3::new(0.0, 0.0, 0.0), Vec3::new(3.0, 0.0, 0.0)))]
        );
    }

    /// A path's short first leg that runs off the line's direction is not joined into it, though
    /// its joint lies within the tolerance of the line through the run's ends: the leg from the
    /// origin to (d, d, 0), d a quarter of the tolerance 1e-5, runs at 45 degrees, the line
    /// through the run's ends at 0, and a curve sweep turns its profile with the path's direction.
    /// A leg whose direction, carried the run's length, stays within the tolerance joins.
    #[test]
    fn a_path_s_short_leg_off_the_line_s_direction_stays_apart() {
        let tol = 1e-5;
        let d = tol / 4.0;
        let pieces = vec![
            path_line([0.0; 3], [d, d, 0.0]),
            path_line([d, d, 0.0], [1.0, 0.0, 0.0]),
        ];
        let out = join_collinear_path_lines(&pieces, tol).unwrap();
        assert_eq!(ends(&out), ends(&pieces));
        let joined = join_collinear_path_lines(
            &[
                path_line([0.0; 3], [0.5, 2e-6, 0.0]),
                path_line([0.5, 2e-6, 0.0], [1.0, 0.0, 0.0]),
            ],
            tol,
        )
        .unwrap();
        assert_eq!(
            ends(&joined),
            vec![Some((Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)))]
        );
    }

    /// A tolerance that is not finite is refused, whatever the pieces: with an infinite one,
    /// every forward-running run of lines would be joined into one line.
    #[test]
    fn a_path_s_join_refuses_a_tolerance_that_is_not_finite() {
        let pieces = vec![
            path_line([0.0; 3], [1.0, 1.0, 0.0]),
            path_line([1.0, 1.0, 0.0], [2.0, 0.0, 0.0]),
        ];
        for tol in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(join_collinear_path_lines(&pieces, tol).is_err(), "{tol}");
            assert!(join_collinear_path_lines(&[], tol).is_err(), "{tol}");
        }
    }

    /// #34056: a section laid over the next one is that one: a quarter of a turn on round a ring,
    /// half a turn on (the planes turned right over, the step in both), and straight on.
    #[test]
    fn a_section_laid_over_the_next_is_the_next() {
        let own = [(5.0, -2.0), (0.0, 5.0), (-5.0, -1.0)];
        // (at `turn` round Z: its middle 50 out, its normal the way the ring runs)
        let round = |turn: f64| {
            let (s, c) = crate::math::det::sin_cos(turn);
            let at = |out: f64, up: f64| Vec3::new((50.0 + out) * c, (50.0 + out) * s, up);
            let points = own.map(|(out, up)| at(out, up));
            ((at(0.0, 0.0), Vec3::new(-s, c, 0.0)), points)
        };
        let up = |z: f64| {
            let points = own.map(|(x, y)| Vec3::new(x, y, z));
            ((Vec3::new(0.0, 0.0, z), Vec3::Z), points)
        };
        let half = std::f64::consts::PI;
        for (from, to) in [
            (round(0.3), round(0.3 + half / 2.0)),
            (round(0.0), round(half)),
            (round(half), round(0.0)),
            (up(1.0), up(9.0)),
        ] {
            let onto = section_onto(from.0, to.0);
            for (p, q) in from.1.into_iter().zip(to.1) {
                let off = onto.transform_point(p).distance(q);
                assert!(off < 1e-9, "{p:?} goes {off} from {q:?}");
            }
        }
    }
}
