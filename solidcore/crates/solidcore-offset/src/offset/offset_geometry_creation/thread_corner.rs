//! The shared endpoint of a thread wall and a rounded cylindrical land.

use super::{
    curve_of, surface_of, ClassObject, OffsetBrep, OffsetExecutive, OffsetGeometryCreation,
    SolutionObject, SolutionRequested, SolutionType, SolverOperation,
};
use crate::curve::curve::CurveKind;
use crate::curve::ellipse::Ellipse;
use crate::error::Result;
use crate::geom::axis2_placement::Axis2Placement;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::surface::cone::Cone;
use crate::surface::procedural_blend::exact::circle_round_torus;
use crate::surface::procedural_sweep::section_order::{
    parallel_cylinder_band, slab_cylinder_band, thread_cap_corner,
};
use crate::surface::procedural_sweep::ScrewMotion;
use crate::surface::surface::{Surface, SurfaceKind};
use solidcore_kernel::blend::fillet_section::interval::box3::{boxed, dot, norm};
use solidcore_kernel::blend::fillet_section::interval::Ivl;

/// A shifted tangent circle is trimmed at the intersections with the screw
/// flanks. Reserve half the quarter-zone endpoint budget for locating those
/// intersections on the lifted curve. A reconstructed edge may have a larger zone.
pub(super) fn rail_lift_tolerance(edge_tolerance: f64, shifted_rail_tolerance: Option<f64>) -> f64 {
    let edge_budget = edge_tolerance / 3.0;
    shifted_rail_tolerance.map_or(edge_budget, |zone| edge_budget.min(zone / 8.0))
}

pub(super) enum ThreadCornerEnd {
    Ordinary,
    BranchMissesCorner,
    Parameter(f64),
}

struct RoundRail<'a> {
    center: Point3,
    radius: f64,
    motion: &'a ScrewMotion,
    cylinder: &'a Cone,
}

fn round_rail(surfaces: [&Surface; 3], tolerance: f64) -> Result<Option<RoundRail<'_>>> {
    let Some(motion) = surfaces
        .into_iter()
        .find_map(|surface| surface.kept_sweep().and_then(|wall| wall.screw()))
    else {
        return Ok(None);
    };
    let Some(cylinder) = surfaces
        .into_iter()
        .find_map(|surface| match surface.kind() {
            SurfaceKind::Cone(cone) if cone.is_cylinder() => Some(cone),
            _ => None,
        })
    else {
        return Ok(None);
    };
    for surface in surfaces {
        if let Some(circle) = tangent_circle(surface, cylinder, tolerance)? {
            if circle.axis.cross(motion.axis()) == Vec3::ZERO {
                return Ok(Some(RoundRail {
                    center: circle.center,
                    radius: circle.radius.mid(),
                    motion,
                    cylinder,
                }));
            }
        }
    }
    Ok(None)
}

struct TangentCircle {
    center: Point3,
    axis: Vec3,
    radius: Ivl,
}

/// The outer circle where an exact circular round meets its cylindrical land.
fn tangent_circle(round: &Surface, land: &Cone, tolerance: f64) -> Result<Option<TangentCircle>> {
    let Some((center, round_axis, major, minor)) = circle_round_torus(round)? else {
        return Ok(None);
    };
    if !(major > minor && minor > tolerance) {
        return Ok(None);
    }
    let frame = land.canonical();
    if frame.semi_angle_deg != 0.0 {
        return Ok(None);
    }
    let land_axis = frame.origin.z_axis();
    let parallel = round_axis.cross(land_axis) == Vec3::ZERO && round_axis.dot(land_axis) != 0.0;
    let band = if parallel {
        parallel_cylinder_band(land, center, land_axis, tolerance / 128.0)?
    } else {
        None
    };
    let (axis, land_radius) = if let Some(band) = band {
        (land_axis, band.radius)
    } else {
        // At the round's axial centre its tangent circle has this exact
        // meridian. Enclose the land on those same rays instead of assuming
        // its reconstructed axis is parallel to the round.
        let Some(band) = slab_cylinder_band(
            &frame.origin,
            center,
            round_axis,
            Ivl::from(0.0),
            Ivl::from(frame.radius),
        ) else {
            return Ok(None);
        };
        (round_axis, band.radius)
    };
    let radius = Ivl::from(major) + Ivl::from(minor);
    Ok(
        ((land_radius - radius).mag() <= tolerance / 64.0).then_some(TangentCircle {
            center,
            axis,
            radius,
        }),
    )
}

impl TangentCircle {
    fn supplies_shifted_rail(&self, moved: &Self, arc: &Ellipse, tolerance: f64) -> bool {
        let arc = arc.canonical();
        let shift = moved.center - self.center;
        // A stored trim can keep the land's frame when the round has its own
        // slightly different frame. Bound the height of every point on the
        // arc about its centre in the round's plane.
        let axis = boxed(self.axis.to_array());
        let x = dot(axis, boxed(arc.position.x_axis().to_array())).mul_f64(arc.radius_x);
        let y = dot(axis, boxed(arc.position.y_axis().to_array())).mul_f64(arc.radius_y);
        let plane_error = (norm([x, y, Ivl::from(0.0)]) / norm(axis)).hi;
        // The unshifted land keeps its axial parameters. After the round translates
        // along the axis, lifting the old land trim would put it on the old height.
        self.axis.cross(moved.axis) == Vec3::ZERO
            && shift.dot(self.axis).abs() > tolerance
            && shift.cross(self.axis).length() <= tolerance / 128.0
            && plane_error <= tolerance / 128.0
            && arc.position.origin().distance(self.center) <= tolerance / 128.0
            && (self.radius - Ivl::from(arc.radius_x)).mag() <= tolerance / 64.0
            && (self.radius - Ivl::from(arc.radius_y)).mag() <= tolerance / 64.0
    }
    /// A generator fixes the angular coordinate of its point on either circle.
    fn moved_generator_end(
        &self,
        moved: &Self,
        point: Point3,
        direction: Vec3,
        tolerance: f64,
    ) -> Option<Point3> {
        if direction == Vec3::ZERO
            || direction.cross(self.axis) != Vec3::ZERO
            || self.axis.cross(moved.axis) != Vec3::ZERO
        {
            return None;
        }
        let q = point - self.center;
        let height = q.dot(self.axis);
        let radial = q - self.axis * height;
        let length = radial.length();
        if !length.is_finite()
            || length <= tolerance
            || height.abs() > tolerance / 4.0
            || (self.radius - Ivl::from(length)).mag() > tolerance / 4.0
        {
            return None;
        }
        Some(moved.center + radial * (moved.radius.mid() / length))
    }
}

fn two_distinct_faces<F: Copy + PartialEq>(faces: &[F]) -> Option<[F; 2]> {
    match faces {
        [a, b] if a != b => Some([*a, *b]),
        _ => None,
    }
}

/// The two contacts must come from different rounds whose own common edge
/// meets the generator at this vertex. Both circles must give the same point.
fn common_round_contact<F: Copy + PartialEq>(
    rails: [Option<(F, Point3)>; 2],
    rounds: Option<[F; 2]>,
    tolerance: f64,
) -> Option<Point3> {
    let [Some((a, p)), Some((b, q))] = rails else {
        return None;
    };
    let rounds = rounds?;
    (a != b && rounds.contains(&a) && rounds.contains(&b) && p.distance(q) <= tolerance / 4.0)
        .then_some(p)
}

impl OffsetGeometryCreation {
    /// Selects the round's original UV trim when the common tangent circle moves
    /// along the axis. The usual lift and trim still run on the extended surfaces.
    ///
    /// The result is whether the round is on the radial side of the edge use.
    pub(super) fn shifted_thread_rail_uses_radial<O: ClassObject>(
        brep: &impl OffsetBrep<O>,
        edge: O,
        [edgeuse, radial]: [O; 2],
        [offset, radial_offset]: [Option<O>; 2],
    ) -> Result<Option<bool>> {
        Ok(
            Self::shifted_thread_rail(brep, edge, [edgeuse, radial], [offset, radial_offset])?
                .map(|(radial, _, _)| radial),
        )
    }

    fn shifted_thread_rail<O: ClassObject>(
        brep: &impl OffsetBrep<O>,
        edge: O,
        [edgeuse, radial]: [O; 2],
        [offset, radial_offset]: [Option<O>; 2],
    ) -> Result<Option<(bool, TangentCircle, TangentCircle)>> {
        let (Some(offset), Some(radial_offset), Some(curve)) =
            (offset, radial_offset, brep.edge_curve(edge)?)
        else {
            return Ok(None);
        };
        let CurveKind::Ellipse(arc) = curve_of(brep, curve)?.kind() else {
            return Ok(None);
        };
        let surface = |edgeuse| -> Result<_> {
            let Some(face) = brep.edgeuse_face(edgeuse)? else {
                return Ok(None);
            };
            brep.face_surface(face)?
                .map(|s| surface_of(brep, s))
                .transpose()
        };
        let (Some(a), Some(b), Some(moved_a), Some(moved_b)) = (
            surface(edgeuse)?,
            surface(radial)?,
            surface(offset)?,
            surface(radial_offset)?,
        ) else {
            return Ok(None);
        };
        let tolerance = brep.edge_tolerance(edge)?;
        for (use_radial, [round, land], [moved_round, moved_land]) in [
            (false, [a, b], [moved_a, moved_b]),
            (true, [b, a], [moved_b, moved_a]),
        ] {
            let (SurfaceKind::Cone(land), SurfaceKind::Cone(moved_land)) =
                (land.kind(), moved_land.kind())
            else {
                continue;
            };
            if let (Some(old), Some(moved)) = (
                tangent_circle(round, land, tolerance)?,
                tangent_circle(moved_round, moved_land, tolerance)?,
            ) {
                if old.supplies_shifted_rail(&moved, arc, tolerance) {
                    return Ok(Some((use_radial, old, moved)));
                }
            }
        }
        Ok(None)
    }

    /// Two cylindrical land faces share a generator where the surface with
    /// the round has also been split. Two distinct tangent arcs bound its
    /// end. Their new circle and the generator's original meridian determine
    /// the very same point from both sides of the split.
    pub(super) fn split_land_end<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        base_edge: O,
        vertex: O,
        curve: O,
        tolerance: f64,
    ) -> Result<Option<f64>> {
        let Some(source) = brep.edge_curve(base_edge)? else {
            return Ok(None);
        };
        let CurveKind::Line(line) = curve_of(brep, source)?.kind() else {
            return Ok(None);
        };
        let Some(lands) = two_distinct_faces(&brep.edge_faces(base_edge)?) else {
            return Ok(None);
        };
        for &face in &lands {
            let Some(surface) = brep.face_surface(face)? else {
                return Ok(None);
            };
            if !matches!(surface_of(brep, surface)?.kind(), SurfaceKind::Cone(land) if land.is_cylinder())
            {
                return Ok(None);
            }
        }
        let incident = brep.vertex_edges(vertex)?;
        if incident.len() != 4 {
            return Ok(None);
        }
        let base = brep.vertex_point(vertex)?;
        let mut rails = [None, None];
        let mut other_edge = None;
        for edge in incident.into_iter().filter(|e| *e != base_edge) {
            let Some([a, b]) = two_distinct_faces(&brep.edge_faces(edge)?) else {
                return Ok(None);
            };
            let (land, round) = match (lands.contains(&a), lands.contains(&b)) {
                (true, false) => (a, b),
                (false, true) => (b, a),
                (false, false) if other_edge.is_none() => {
                    other_edge = Some([a, b]);
                    continue;
                }
                _ => return Ok(None),
            };
            let mut matched = None;
            for eu in brep.edge_edgeuses(edge)? {
                let Some(off) = executive.offset_edgeuse(eu) else {
                    continue;
                };
                if brep.edgeuse_face(eu)? != Some(land) {
                    continue;
                }
                let Some(radial) = brep.edgeuse_radial(eu)? else {
                    continue;
                };
                if brep.edgeuse_face(radial)? != Some(round) {
                    continue;
                }
                let Some((true, old, new)) = Self::shifted_thread_rail(
                    brep,
                    edge,
                    [eu, radial],
                    [Some(off), executive.offset_edgeuse(radial)],
                )?
                else {
                    continue;
                };
                matched = old.moved_generator_end(&new, base, line.line_vector(), tolerance);
                break;
            }
            let Some(point) = matched else {
                return Ok(None);
            };
            let slot = if land == lands[0] {
                &mut rails[0]
            } else {
                &mut rails[1]
            };
            if slot.replace((round, point)).is_some() {
                return Ok(None);
            }
        }
        let Some(point) = common_round_contact(rails, other_edge, tolerance) else {
            return Ok(None);
        };
        Self::project_thread_endpoint(k, brep, curve, point, tolerance, tolerance / 4.0)
    }

    /// The cylinder and torus are tangent on their outer rail. Use the rail's
    /// perpendicular plane to isolate the screw corner, then prove the
    /// resulting point belongs to the actual edge curve.
    pub(super) fn thread_round_end_parameter<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        base_edge: O,
        vertex: O,
        curve: O,
        tolerance: f64,
    ) -> Result<ThreadCornerEnd> {
        if let Some(root) =
            Self::terminal_meridian_end(k, brep, executive, base_edge, vertex, curve, tolerance)?
        {
            return Ok(ThreadCornerEnd::Parameter(root));
        }
        let mut faces = Vec::new();
        for edge in brep.vertex_edges(vertex)? {
            for edgeuse in brep.edge_edgeuses(edge)? {
                let Some(face) = brep.edgeuse_face(edgeuse)? else {
                    continue;
                };
                let target = match executive.offset_edgeuse(edgeuse) {
                    Some(target) => brep.edgeuse_face(target)?,
                    None => None,
                };
                match faces.iter_mut().find(|(source, _)| *source == face) {
                    Some((_, mapped @ None)) => *mapped = target,
                    Some(_) => {}
                    None => faces.push((face, target)),
                }
            }
        }
        let [(a, Some(x)), (b, Some(y)), (c, Some(z))] = faces.as_slice() else {
            return Ok(ThreadCornerEnd::Ordinary);
        };
        let surface = |face| -> Result<_> {
            brep.face_surface(face)?
                .map(|s| surface_of(brep, s))
                .transpose()
        };
        let (Some(a), Some(b), Some(c), Some(x), Some(y), Some(z)) = (
            surface(*a)?,
            surface(*b)?,
            surface(*c)?,
            surface(*x)?,
            surface(*y)?,
            surface(*z)?,
        ) else {
            return Ok(ThreadCornerEnd::Ordinary);
        };
        let Some(old) = round_rail([a, b, c], tolerance)? else {
            return Ok(ThreadCornerEnd::Ordinary);
        };
        let Some(new) = round_rail([x, y, z], tolerance)? else {
            return Ok(ThreadCornerEnd::Ordinary);
        };
        let axis = old.motion.axis();
        let base = brep.vertex_point(vertex)?;
        let q = base - old.center;
        let height = q.dot(axis);
        if old.motion != new.motion
            || height.abs() > tolerance
            || ((q - axis * height).length() - old.radius).abs() > tolerance
        {
            return Ok(ThreadCornerEnd::Ordinary);
        }
        let Some(wall) = [x, y, z].into_iter().find_map(|surface| {
            surface
                .kept_sweep()
                .filter(|wall| wall.normal_offset_source().is_some())
        }) else {
            return Ok(ThreadCornerEnd::Ordinary);
        };
        let radial = if axis.x == 0.0 { Vec3::X } else { Vec3::Y };
        let plane = Axis2Placement::new(new.center, radial, axis.cross(radial));
        let Some(corner) = super::ignore_soft(thread_cap_corner(
            k,
            wall,
            new.cylinder,
            &plane,
            tolerance / 16.0,
        ))?
        .flatten() else {
            return Ok(ThreadCornerEnd::Ordinary);
        };
        let offset = corner - new.center;
        let radial = offset - axis * offset.dot(axis);
        if (corner - base).dot(axis).abs() >= old.motion.pitch().abs() * 0.5 || radial.dot(q) <= 0.0
        {
            return Ok(ThreadCornerEnd::Ordinary);
        }
        let root =
            Self::project_thread_endpoint(k, brep, curve, corner, tolerance, tolerance / 4.0)?;
        Ok(root.map_or(
            ThreadCornerEnd::BranchMissesCorner,
            ThreadCornerEnd::Parameter,
        ))
    }

    /// The constructed point must have one passage on the actual intersection
    /// curve. Repeated reports of one parameter do not represent another passage.
    pub(super) fn project_thread_endpoint<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        curve: O,
        point: Point3,
        tolerance: f64,
        distance_limit: f64,
    ) -> Result<Option<f64>> {
        let roots = Self::point_solve(
            k,
            brep,
            curve,
            SolverOperation::Minimize,
            point,
            tolerance,
            None,
            SolutionRequested::All,
        )?;
        unique_thread_projection(k, curve_of(brep, curve)?, &roots, point, distance_limit)
    }
}

fn unique_thread_projection<O: SolutionObject>(
    k: &Kernel,
    curve: &super::Curve,
    roots: &super::SolutionArray<O>,
    point: Point3,
    distance_limit: f64,
) -> Result<Option<f64>> {
    let mut closest: Option<(f64, f64)> = None;
    for solution in roots.as_slice() {
        let t = solution.start.param(0)?;
        let gap = curve.evaluate_point(k, t)?.distance(point);
        if gap > distance_limit {
            continue;
        }
        if solution.solution_type == SolutionType::RangeOfValues {
            return Ok(None);
        }
        if let Some((prior, _)) = closest {
            let parameter_tol = 64.0 * f64::EPSILON * (1.0 + prior.abs().max(t.abs()));
            if (prior - t).abs() > parameter_tol {
                return Ok(None);
            }
        }
        if closest.is_none_or(|(_, prior_gap)| gap < prior_gap) {
            closest = Some((t, gap));
        }
    }
    Ok(closest.map(|(t, _)| t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_shifted_tangent_circle_reserves_half_the_endpoint_zone() {
        let zone = 1.0 / 1024.0;
        let edge_at: f64 = 3.0 * zone / 8.0;
        assert_eq!(
            rail_lift_tolerance(edge_at.next_down(), Some(zone)),
            edge_at.next_down() / 3.0
        );
        assert_eq!(rail_lift_tolerance(edge_at, Some(zone)), zone / 8.0);
        assert_eq!(
            rail_lift_tolerance(edge_at.next_up(), Some(zone)),
            zone / 8.0
        );
    }

    #[test]
    fn an_ordinary_edge_keeps_its_own_lift_tolerance() {
        let body_zone = 1e-5;
        let reconstructed_edge_zone = 4.0 * body_zone;
        let ordinary = rail_lift_tolerance(reconstructed_edge_zone, None);
        let shifted = rail_lift_tolerance(reconstructed_edge_zone, Some(body_zone));
        assert_eq!(ordinary, reconstructed_edge_zone / 3.0);
        assert!(ordinary > body_zone / 4.0);
        assert_eq!(shifted, body_zone / 8.0);
    }

    #[test]
    fn split_land_needs_two_distinct_faces_and_two_independent_contacts() {
        let p = Vec3::new(1.0, 2.0, 3.0);
        let a = Some((10, p));
        let b = Some((20, p));
        let both = Some([20, 10]);
        assert_eq!(two_distinct_faces(&[8]), None); // same face on both sides of a periodic seam
        assert_eq!(two_distinct_faces(&[8, 8]), None);
        assert_eq!(two_distinct_faces(&[8, 9, 10]), None); // a foreign radial use
        assert_eq!(two_distinct_faces(&[8, 9]), Some([8, 9]));
        assert_eq!(common_round_contact([a, b], both, 2e-5), Some(p));
        assert_eq!(common_round_contact([a, None], both, 2e-5), None);
        assert_eq!(common_round_contact([None, b], both, 2e-5), None);
        assert_eq!(common_round_contact([a, a], both, 2e-5), None);
        assert_eq!(common_round_contact([a, b], Some([10, 30]), 2e-5), None);
        assert_eq!(
            common_round_contact([a, Some((20, p + Vec3::Y * 0.001))], both, 2e-5),
            None
        );
    }

    #[test]
    fn the_source_generator_end_must_be_inside_the_quarter_zone() {
        // Binary-exact coordinates distinguish contact and either adjacent float.
        let old = TangentCircle {
            center: Vec3::ZERO,
            axis: Vec3::Y,
            radius: Ivl::from(4.),
        };
        let new = TangentCircle {
            center: Vec3::Y * 0.25,
            axis: Vec3::Y,
            radius: Ivl::from(5.),
        };
        let tolerance = 1.0 / 1024.0;
        let h: f64 = tolerance / 4.;
        for (height, allowed) in [(h.next_down(), true), (h, true), (h.next_up(), false)] {
            assert_eq!(
                old.moved_generator_end(&new, Vec3::new(4., height, 0.), Vec3::Y, tolerance)
                    .is_some(),
                allowed
            );
        }
        // The radius check encloses floating point subtraction. Exactly on the
        // zone boundary its outward-rounded interval can reach beyond it.
        let at = 4.0 + h;
        for (radius, allowed) in [(at.next_down(), true), (at, false), (at.next_up(), false)] {
            assert_eq!(
                old.moved_generator_end(&new, Vec3::X * radius, Vec3::Y, tolerance)
                    .is_some(),
                allowed
            );
        }
    }

    #[test]
    fn two_separate_passages_of_the_same_physical_corner_have_no_projection() {
        use crate::curve::curve::p1::GlobalPointSolveOptions;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::surface::surface::p4::NoObject;
        let k = Kernel::default();
        // Two diagonal segments pass through the origin at different parameters.
        let points =
            [(-1., -1.), (1., 1.), (-1., 1.), (1., -1.)].map(|(x, y)| CPoint::new(x, y, 0., NOW));
        let curve = super::super::Curve::from(
            BSplineCurve::from_data(3, 3, 5, 1, &points, &[0., 0., 1., 2., 3., 3.]).unwrap(),
        );
        let measure = |point| {
            let roots: super::super::SolutionArray<NoObject> = curve
                .global_point_solve(
                    &k,
                    &curve.natural_interval(),
                    SolverOperation::Minimize,
                    point,
                    1e-8,
                    SolutionRequested::All,
                    &GlobalPointSolveOptions::default(),
                )
                .unwrap();
            if point == Vec3::ZERO {
                let matches = |expected: f64| {
                    roots.as_slice().iter().any(|root| {
                        let t = root.start.param(0).unwrap();
                        (t - expected).abs() <= 1e-8
                            && curve.evaluate_point(&k, t).unwrap().distance(point) <= 1e-7
                    })
                };
                assert!(matches(0.5) && matches(2.5));
            }
            unique_thread_projection(&k, &curve, &roots, point, 1e-7).unwrap()
        };
        assert!(measure(Vec3::new(-0.5, -0.5, 0.)).is_some());
        assert_eq!(measure(Vec3::ZERO), None);
        assert_eq!(measure(Vec3::Z), None);
    }

    #[test]
    fn a_split_generator_uses_the_shifted_tangent_circle_on_its_own_meridian() {
        let old = TangentCircle {
            center: Vec3::new(1.0, 33.0, -50.0),
            axis: Vec3::Y,
            radius: Ivl::from(5.0),
        };
        let moved = TangentCircle {
            center: Vec3::new(1.0, 32.95, -50.0),
            axis: -Vec3::Y,
            radius: Ivl::from(5.05),
        };
        let point = Vec3::new(1.0, 33.0, -55.0);
        let expected = Vec3::new(1.0, 32.95, -55.05);
        assert_eq!(
            old.moved_generator_end(&moved, point, Vec3::Y, 2e-5),
            Some(expected)
        );
        assert_eq!(
            old.moved_generator_end(&moved, point, -Vec3::Y, 2e-5),
            Some(expected)
        );
        assert_eq!(
            old.moved_generator_end(&moved, point + Vec3::Y * 0.005, Vec3::Y, 2e-5),
            None
        );
        assert_eq!(
            old.moved_generator_end(&moved, point + Vec3::Z * 0.005, Vec3::Y, 2e-5),
            None
        );
        assert_eq!(old.moved_generator_end(&moved, point, Vec3::Z, 2e-5), None);
        assert_eq!(
            old.moved_generator_end(&moved, point, Vec3::ZERO, 2e-5),
            None
        );
    }

    #[test]
    fn only_a_common_circle_translated_along_the_axis_uses_the_round_trim() {
        let k = Kernel::default();
        let tolerance = 2e-5;
        let original = TangentCircle {
            center: Vec3::ZERO,
            axis: Vec3::Z,
            radius: Ivl::from(5.0),
        };
        let moved = TangentCircle {
            center: Vec3::Z * 0.2,
            axis: Vec3::Z,
            radius: Ivl::from(4.8),
        };
        let circle = |center, radius| {
            let frame = Axis2Placement::new(center, Vec3::X, Vec3::Y);
            Ellipse::create_canonical_circle(&k, &frame, radius, None, None).unwrap()
        };
        let arc = circle(Vec3::ZERO, 5.0);
        assert!(original.supplies_shifted_rail(&moved, &arc, tolerance));
        assert!(!original.supplies_shifted_rail(&original, &arc, tolerance));
        assert!(!original.supplies_shifted_rail(&moved, &circle(Vec3::ZERO, 4.9), tolerance));
        assert!(!original.supplies_shifted_rail(&moved, &circle(Vec3::Z * 0.1, 5.0), tolerance));
        let transverse = TangentCircle {
            center: Vec3::new(0.1, 0.0, 0.2),
            ..moved
        };
        assert!(!original.supplies_shifted_rail(&transverse, &arc, tolerance));
    }
}
