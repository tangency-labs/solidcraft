//! The physical split between two pieces of one offset screw flank.

use super::thread_corner::ThreadCornerEnd;
use super::{
    b_spline_part, curve_of, dangling, store_curve, surface_of, ClassObject, KeepOld, OffsetBrep,
    OffsetExecutive, OffsetGeometryCreation, SolutionObject,
};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::surface::procedural_blend::exact::circle_round_torus;
use crate::surface::procedural_sweep::meridian_separator::{
    build_meridian_separator, controls_in_meridian,
};
use crate::surface::procedural_sweep::section_order::coaxial_cylinder_radius;
use crate::surface::procedural_sweep::ProceduralSweep;
use crate::surface::surface::SurfaceKind;
use solidcore_kernel::blend::fillet_section::interval::Ivl;

fn span_station(a: &ProceduralSweep, b: &ProceduralSweep) -> Option<f64> {
    let a = a.stations();
    let b = b.stations();
    match (a.first(), a.last(), b.first(), b.last()) {
        (_, Some(&end), Some(&start), _) if end == start => Some(end),
        (Some(&start), _, _, Some(&end)) if end == start => Some(end),
        _ => None,
    }
}

fn source_uses_station<O: ClassObject>(
    brep: &impl OffsetBrep<O>,
    edgeuse: O,
    sweep: &ProceduralSweep,
    station: f64,
    slack: f64,
) -> Result<bool> {
    let Some(handle) = brep.edgeuse_uv_trim_curve(edgeuse)? else {
        return Ok(false);
    };
    let Some(trim) = b_spline_part(curve_of(brep, handle)?)? else {
        return Ok(false);
    };
    let uv = trim.canonical()?;
    // Positive weights make the complete trim lie in the convex hull of its controls.
    if uv.weights.iter().any(|w| !w.is_finite() || *w <= 0.0) {
        return Ok(false);
    }
    Ok(!uv.control_points.is_empty()
        && uv.control_points.iter().all(|p| {
            let q = sweep
                .definition_parameters(crate::math::Point2::new(p.x, p.y))
                .y;
            q.is_finite() && (Ivl::from(q) - Ivl::from(station)).mag() <= slack
        }))
}

fn edge_is_in_meridian<O: ClassObject>(
    k: &Kernel,
    brep: &impl OffsetBrep<O>,
    edge: O,
    [origin, axis, radial]: [Vec3; 3],
    station: f64,
    tolerance: f64,
) -> Result<bool> {
    use crate::surface::surface::exact_pieces::trim_unsnapped;

    let Some(handle) = brep.edge_curve(edge)? else {
        return Ok(false);
    };
    let interval = brep.edge_interval(edge)?;
    let mut curve = curve_of(brep, handle)?.clone_for_evaluation()?;
    let _ = curve.set_owner(None, None);
    if let Err(error) = trim_unsnapped(k, &mut curve, interval, "offset::thread_separator") {
        return if error.is_unported_or_cancelled() {
            Err(error)
        } else {
            Ok(false)
        };
    }
    let Some(spline) = b_spline_part(&curve)? else {
        return Ok(false);
    };
    let data = spline.canonical()?;
    Ok(data.weights.iter().all(|w| w.is_finite() && *w > 0.0)
        && controls_in_meridian(
            &data.control_points,
            [origin, axis, radial],
            station,
            tolerance,
        ))
}

/// The cap and the two offset faces on one of its circular boundary edges.
fn mapped_cap_rim<O: ClassObject + SolutionObject>(
    brep: &impl OffsetBrep<O>,
    executive: &impl OffsetExecutive<O>,
    rim: O,
    round: O,
) -> Result<Option<(O, O, O)>> {
    let pair = brep.edge_faces(rim)?;
    let &[a, b] = pair.as_slice() else {
        return Ok(None);
    };
    let cap = if a == round && b != round {
        b
    } else if b == round && a != round {
        a
    } else {
        return Ok(None);
    };
    let (mut mapped_cap, mut mapped_round) = (None, None);
    for u in brep.edge_edgeuses(rim)? {
        let Some(f) = brep.edgeuse_face(u)? else {
            continue;
        };
        let Some(t) = executive.offset_edgeuse(u) else {
            continue;
        };
        let Some(target) = brep.edgeuse_face(t)? else {
            continue;
        };
        let slot = if cap == f {
            &mut mapped_cap
        } else if round == f {
            &mut mapped_round
        } else {
            return Ok(None);
        };
        if slot.is_some_and(|prior| prior != target) {
            return Ok(None);
        }
        *slot = Some(target);
    }
    let (Some(target_cap), Some(target_round)) = (mapped_cap, mapped_round) else {
        return Ok(None);
    };
    Ok(Some((cap, target_cap, target_round)))
}

/// Transfer the source azimuth between coaxial tangent circles. The source
/// vertex must lie on its own circle within the endpoint budget.
fn moved_cap_meridian(
    (centre, axis, radius): (Vec3, Vec3, f64),
    (new_centre, new_axis, new_radius): (Vec3, Vec3, f64),
    base: Vec3,
    tolerance: f64,
) -> Option<(Vec3, Vec3)> {
    if axis.cross(new_axis) != Vec3::ZERO
        || (new_centre - centre).cross(axis).length() > tolerance / 8.0
    {
        return None;
    }
    let q = base - centre;
    let height = q.dot(axis);
    let radial = q - axis * height;
    let length = radial.length();
    if !(length.is_finite()
        && length > tolerance
        && height.abs() <= tolerance / 4.0
        && (length - radius).abs() <= tolerance / 4.0)
    {
        return None;
    }
    let radial = radial.unitize().ok()?;
    Some((radial, new_centre + radial * new_radius))
}

fn cylindrical_end<O: ClassObject + SolutionObject>(
    k: &Kernel,
    brep: &mut impl OffsetBrep<O>,
    executive: &mut impl OffsetExecutive<O>,
    vertex: O,
    flank_faces: [O; 2],
    origin: Vec3,
    axis: Vec3,
) -> Result<Option<Ivl>> {
    let mut incident = Vec::new();
    let mut faces = Vec::new();
    let mut old_radius: Option<Ivl> = None;
    let mut radius: Option<Ivl> = None;
    for edge in brep.vertex_edges(vertex)? {
        for eu in brep.edge_edgeuses(edge)? {
            let Some(face) = brep.edgeuse_face(eu)? else {
                continue;
            };
            if flank_faces.contains(&face) || faces.contains(&face) {
                continue;
            }
            if !incident.contains(&face) {
                incident.push(face);
            }
            let Some(offset_use) = executive.offset_edgeuse(eu) else {
                continue;
            };
            let target = brep
                .edgeuse_face(offset_use)?
                .ok_or(dangling("cylinder offset use without a face"))?;
            let old = brep
                .face_surface(face)?
                .ok_or(dangling("cylinder face without a surface"))?;
            let target = brep
                .face_surface(target)?
                .ok_or(dangling("cylinder offset face without a surface"))?;
            let (SurfaceKind::Cone(old), SurfaceKind::Cone(new)) = (
                surface_of(brep, old)?.kind_with_nurb(k)?,
                surface_of(brep, target)?.kind_with_nurb(k)?,
            ) else {
                return Ok(None);
            };
            let Some(source_radius) = coaxial_cylinder_radius(old, origin, axis)? else {
                return Ok(None);
            };
            if old_radius
                .is_some_and(|prior| prior.hi < source_radius.lo || source_radius.hi < prior.lo)
            {
                return Ok(None);
            }
            old_radius = Some(old_radius.map_or(source_radius, |prior| prior.hull(source_radius)));
            let Some(new_radius) = coaxial_cylinder_radius(new, origin, axis)? else {
                return Ok(None);
            };
            if let Some(prior) = radius {
                if prior.hi < new_radius.lo || new_radius.hi < prior.lo {
                    return Ok(None);
                }
            }
            radius = Some(radius.map_or(new_radius, |prior| prior.hull(new_radius)));
            faces.push(face);
        }
    }
    if incident.len() != faces.len() {
        return Ok(None);
    }
    let Some(old_radius) = old_radius else {
        return Ok(None);
    };
    let point = brep.vertex_point(vertex)?;
    let mut square = Ivl::from(0.0);
    for ((p, o), k) in [point.x, point.y, point.z]
        .into_iter()
        .zip([origin.x, origin.y, origin.z])
        .zip([axis.x, axis.y, axis.z])
    {
        if k == 0.0 {
            let v = Ivl::from(p) - Ivl::from(o);
            square = square + v * v;
        }
    }
    if (square.sqrt() - old_radius).mag() > brep.brep_tolerance(vertex)? * 0.5 {
        return Ok(None);
    }
    Ok(radius)
}

/// The radial plane carried by a generator shared by two charts of one cylinder.
/// The charts must still share a literal cylinder after the offset.
fn land_generator_plane<O: ClassObject + SolutionObject>(
    brep: &impl OffsetBrep<O>,
    executive: &impl OffsetExecutive<O>,
    seam: O,
    vertex: O,
    axis: Vec3,
    tolerance: f64,
) -> Result<Option<(Vec3, Vec3)>> {
    let Some(edge) = brep.edgeuse_edge(seam)? else {
        return Ok(None);
    };
    let Some(curve) = brep.edge_curve(edge)? else {
        return Ok(None);
    };
    let super::CurveKind::Line(line) = curve_of(brep, curve)?.kind() else {
        return Ok(None);
    };
    if line.canonical().vector.cross(axis) != Vec3::ZERO {
        return Ok(None);
    }
    let base = brep.vertex_point(vertex)?;
    if (base - line.canonical().point).cross(axis).length() > tolerance / 8.0 {
        return Ok(None);
    }
    let Some(radial) = brep.edgeuse_radial(seam)? else {
        return Ok(None);
    };
    let face = |eu| {
        brep.edgeuse_face(eu)?
            .ok_or(dangling("generator use without face"))
    };
    let [a, b] = [face(seam)?, face(radial)?];
    if a == b {
        return Ok(None);
    }
    let [Some(p), Some(q)] = [seam, radial].map(|eu| executive.offset_edgeuse(eu)) else {
        return Ok(None);
    };
    let cylinder = |f| -> Result<_> {
        let Some(id) = brep.face_surface(f)? else {
            return Ok(None);
        };
        let SurfaceKind::Cone(cone) = surface_of(brep, id)?.kind() else {
            return Ok(None);
        };
        Ok(cone.is_cylinder().then(|| cone.canonical()))
    };
    let (Some(a), Some(b), Some(p), Some(q)) = (
        cylinder(a)?,
        cylinder(b)?,
        cylinder(face(p)?)?,
        cylinder(face(q)?)?,
    ) else {
        return Ok(None);
    };
    if a != b || p != q {
        return Ok(None);
    }
    let old_center = a.origin.origin();
    let new_center = p.origin.origin();
    if (new_center - old_center).cross(axis).length() > tolerance / 64.0 {
        return Ok(None);
    }
    let ray = base - old_center;
    let normal = axis.cross(ray);
    Ok((normal.length() > tolerance).then_some((new_center, normal)))
}

impl OffsetGeometryCreation {
    /// A finite helical edge crosses the generator's radial plane once on
    /// its own ray and turn. Use this end instead of a root on another turn.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn thread_land_end_on_original_turn<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        edgeuses: [Option<O>; 2],
        vertex: O,
        curve: O,
        tolerance: f64,
    ) -> Result<Option<f64>> {
        let mut motion = None;
        let mut cylindrical_side = false;
        for eu in edgeuses.into_iter().flatten() {
            let Some(target) = executive.offset_edgeuse(eu) else {
                return Ok(None);
            };
            let Some(face) = brep.edgeuse_face(target)? else {
                return Ok(None);
            };
            let Some(id) = brep.face_surface(face)? else {
                return Ok(None);
            };
            let surface = surface_of(brep, id)?;
            if let Some(sweep) = surface
                .kept_sweep()
                .filter(|sweep| sweep.normal_offset_source().is_some())
            {
                motion = sweep.screw();
            }
            cylindrical_side |=
                matches!(surface.kind(), SurfaceKind::Cone(cone) if cone.is_cylinder());
        }
        let (Some(motion), true) = (motion, cylindrical_side) else {
            return Ok(None);
        };
        let axis = motion.axis();
        let base = brep.vertex_point(vertex)?;
        let edges = brep.vertex_edges(vertex)?;
        let mut faces = Vec::new();
        let mut plane = None;
        for edge in edges {
            for edgeuse in brep.edge_edgeuses(edge)? {
                let Some(face) = brep.edgeuse_face(edgeuse)? else {
                    continue;
                };
                if !faces.contains(&face) {
                    faces.push(face);
                }
                if plane.is_none() {
                    plane =
                        land_generator_plane(brep, executive, edgeuse, vertex, axis, tolerance)?;
                }
            }
        }
        let (Some((center, normal)), 3) = (plane, faces.len()) else {
            return Ok(None);
        };
        Self::thread_edge_at_meridian(
            k,
            brep,
            curve,
            [center, normal, axis],
            base,
            motion.pitch(),
            tolerance,
        )
    }

    /// Locate the end of the round's periodic meridian on its terminal plane.
    /// Both pieces of the circular boundary share the same plane and round.
    pub(super) fn terminal_meridian_end<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        edge: O,
        vertex: O,
        curve: O,
        tolerance: f64,
    ) -> Result<Option<f64>> {
        use crate::offset::screw_reach::cap_contact;

        if !executive.refines_rounded_thread_corners() {
            return Ok(None);
        }
        let faces = brep.edge_faces(edge)?;
        let &[round] = faces.as_slice() else {
            return Ok(None);
        };
        let Some(old_round) = brep.face_surface(round)? else {
            return Ok(None);
        };
        if circle_round_torus(surface_of(brep, old_round)?)?.is_none()
            || brep.edge_is_lamina(edge)?
        {
            return Ok(None);
        }
        let edges = brep.vertex_edges(vertex)?;
        if !edges.contains(&edge) {
            return Ok(None);
        }
        let mut rims = edges.into_iter().filter(|e| *e != edge);
        let (Some(first), Some(second), None) = (rims.next(), rims.next(), rims.next()) else {
            return Ok(None);
        };
        let Some(faces) = mapped_cap_rim(brep, executive, first, round)? else {
            return Ok(None);
        };
        if mapped_cap_rim(brep, executive, second, round)? != Some(faces) {
            return Ok(None);
        }
        let (cap, target_cap, target_round) = faces;
        let (Some(cap), Some(target_cap), Some(target_round)) = (
            brep.face_surface(cap)?,
            brep.face_surface(target_cap)?,
            brep.face_surface(target_round)?,
        ) else {
            return Ok(None);
        };
        let [SurfaceKind::Plane(cap), SurfaceKind::Plane(target)] = [
            surface_of(brep, cap)?.kind_with_nurb(k)?,
            surface_of(brep, target_cap)?.kind_with_nurb(k)?,
        ] else {
            return Ok(None);
        };
        let Some((centre, axis, radius)) = cap_contact(
            surface_of(brep, old_round)?,
            cap.position(),
            tolerance / 8.0,
        )?
        else {
            return Ok(None);
        };
        let Some((new_centre, new_axis, new_radius)) = cap_contact(
            surface_of(brep, target_round)?,
            target.position(),
            tolerance / 8.0,
        )?
        else {
            return Ok(None);
        };
        let Some((radial, point)) = moved_cap_meridian(
            (centre, axis, radius),
            (new_centre, new_axis, new_radius),
            brep.vertex_point(vertex)?,
            tolerance,
        ) else {
            return Ok(None);
        };
        if !edge_is_in_meridian(k, brep, edge, [centre, axis, radial], 0.0, tolerance / 8.0)?
            || !brep.edge_is_seam_of_face_surface(k, edge, round)?
        {
            return Ok(None);
        }
        Self::project_thread_endpoint(k, brep, curve, point, tolerance, tolerance / 4.0)
    }

    /// The two pieces of the same screw/round intersection also meet at the
    /// seam of the round. Establish that this is a radial seam before asking
    /// the intersection curve for its passage at that azimuth.
    pub(super) fn thread_round_seam_end<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        edgeuses: [Option<O>; 2],
        vertex: O,
        curve: O,
        tolerance: f64,
    ) -> Result<ThreadCornerEnd> {
        let mut motion = None;
        let mut round = None;
        for eu in edgeuses.into_iter().flatten() {
            let (Some(face), Some(target)) = (brep.edgeuse_face(eu)?, executive.offset_edgeuse(eu))
            else {
                return Ok(ThreadCornerEnd::Ordinary);
            };
            let Some(target_face) = brep.edgeuse_face(target)? else {
                return Ok(ThreadCornerEnd::Ordinary);
            };
            let (Some(old), Some(new)) =
                (brep.face_surface(face)?, brep.face_surface(target_face)?)
            else {
                return Ok(ThreadCornerEnd::Ordinary);
            };
            let surface = surface_of(brep, new)?;
            if let Some(sweep) = surface
                .kept_sweep()
                .filter(|wall| wall.normal_offset_source().is_some())
            {
                motion = sweep.screw().map(|screw| (screw.axis(), screw.pitch()));
            } else if let (Some(old), Some(new)) = (
                circle_round_torus(surface_of(brep, old)?)?,
                circle_round_torus(surface)?,
            ) {
                round = Some((face, old, new));
            }
        }
        let (Some((axis, pitch)), Some((face, (old, old_axis, _, _), (new, new_axis, _, _)))) =
            (motion, round)
        else {
            return Ok(ThreadCornerEnd::Ordinary);
        };
        if axis.cross(old_axis) != Vec3::ZERO
            || axis.cross(new_axis) != Vec3::ZERO
            || (new - old).cross(axis).length() > tolerance / 64.0
        {
            return Ok(ThreadCornerEnd::Ordinary);
        }
        let base = brep.vertex_point(vertex)?;
        let relative = base - old;
        let radial = relative - axis * relative.dot(axis);
        if radial.length() <= tolerance {
            return Ok(ThreadCornerEnd::Ordinary);
        }
        let radial = radial.unitize()?;
        let edges = brep.vertex_edges(vertex)?;
        if edges.len() != 3 {
            return Ok(ThreadCornerEnd::Ordinary);
        }
        for edge in edges {
            if brep.edge_faces(edge)?.as_slice() == [face]
                && !brep.edge_is_lamina(edge)?
                && edge_is_in_meridian(k, brep, edge, [old, axis, radial], 0.0, tolerance / 8.0)?
            {
                let root = Self::thread_edge_at_meridian(
                    k,
                    brep,
                    curve,
                    [new, axis.cross(radial), axis],
                    base,
                    pitch,
                    tolerance,
                )?;
                return Ok(root.map_or(
                    ThreadCornerEnd::BranchMissesCorner,
                    ThreadCornerEnd::Parameter,
                ));
            }
        }
        Ok(ThreadCornerEnd::Ordinary)
    }

    fn thread_edge_at_meridian<O: ClassObject>(
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        curve: O,
        [center, normal, axis]: [Vec3; 3],
        base: Vec3,
        pitch: f64,
        tolerance: f64,
    ) -> Result<Option<f64>> {
        let normal = normal.unitize()?;
        let ray = normal.cross(axis);
        let curve = curve_of(brep, curve)?;
        let parameters =
            super::ignore_soft(crate::intersect::api_intersectors::curve_plane_parameters(
                k,
                curve,
                &curve.natural_interval(),
                center,
                normal,
            ))?;
        let mut chosen = None;
        for param in parameters.into_iter().flatten() {
            let point = curve.evaluate_point(k, param)?;
            let q = point - center;
            if q.dot(ray) <= 0.0
                || q.dot(normal).abs() > tolerance / 8.0
                || (point - base).dot(axis).abs() >= pitch.abs() * 0.5
            {
                continue;
            }
            if chosen.is_some() {
                return Ok(None);
            }
            chosen = Some(param);
        }
        Ok(chosen)
    }

    pub(super) fn extend_thread_separator<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        source_uses: [O; 2],
        target_uses: [O; 2],
    ) -> Result<bool> {
        if !executive.refines_thread_corners() {
            return Ok(false);
        }
        let face = |brep: &dyn OffsetBrep<O>, eu| {
            brep.edgeuse_face(eu)?
                .ok_or(dangling("separator use without a face"))
        };
        let surface = |brep: &dyn OffsetBrep<O>, f| {
            brep.face_surface(f)?
                .ok_or(dangling("separator face without a surface"))
        };
        let [left, right] = source_uses;
        let flank_faces = [face(brep, left)?, face(brep, right)?];
        let [a, b] = flank_faces;
        if a == b {
            return Ok(false);
        }
        let (old_a, old_b) = (
            surface_of(brep, surface(brep, a)?)?.kept_sweep(),
            surface_of(brep, surface(brep, b)?)?.kept_sweep(),
        );
        let (Some(old_a), Some(old_b)) = (old_a, old_b) else {
            return Ok(false);
        };
        let (Some(a), Some(b)) = (old_a.affine_screw_source()?, old_b.affine_screw_source()?)
        else {
            return Ok(false);
        };
        let (Some(motion), Some(station)) = (old_a.screw(), span_station(old_a, old_b)) else {
            return Ok(false);
        };
        if a != b || a.distance != 0.0 || old_a.screw() != old_b.screw() {
            return Ok(false);
        }
        let (origin, axis, pitch) = (motion.origin(), motion.axis(), motion.pitch());
        let source = a;
        let [p, q] = a.points;
        let radial = [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z]
            .into_iter()
            .find(|&r| {
                let f = axis.cross(r);
                axis.dot(r) == 0.0
                    && [p, q].into_iter().all(|p| {
                        (p - origin).dot(r) > 0.0
                            && [p.x, p.y, p.z]
                                .into_iter()
                                .zip([origin.x, origin.y, origin.z])
                                .zip([f.x, f.y, f.z])
                                .all(|((p, o), f)| f == 0.0 || p == o)
                    })
            });
        let Some(radial) = radial else {
            return Ok(false);
        };
        let edge = brep
            .edgeuse_edge(left)?
            .ok_or(dangling("separator use without an edge"))?;
        let tolerance = brep.brep_tolerance(edge)?;
        // The authored source is a straight radial profile. A rational polar
        // span turns at no more than twice its angular parameter rate here.
        let speed = 2.0 * ((p - origin).length().max((q - origin).length()) + motion.pitch().abs());
        let slack = tolerance / (8.0 * speed);
        if !source_uses_station(brep, left, old_a, station, slack)?
            || !source_uses_station(brep, right, old_b, station, slack)?
            || !edge_is_in_meridian(
                k,
                brep,
                edge,
                [origin, axis, radial],
                station,
                tolerance * 0.25,
            )?
        {
            return Ok(false);
        }
        let first = brep
            .edge_vertex(edge)?
            .ok_or(dangling("separator without a start"))?;
        let Some(last) = brep.edge_other_vertex(edge, first)? else {
            return Ok(false);
        };
        let Some(a) = cylindrical_end(k, brep, executive, first, flank_faces, origin, axis)? else {
            return Ok(false);
        };
        let Some(b) = cylindrical_end(k, brep, executive, last, flank_faces, origin, axis)? else {
            return Ok(false);
        };
        if !(a.hi < b.lo || b.hi < a.lo) {
            return Ok(false);
        }
        let [left_offset, right_offset] = target_uses;
        let left_surface = surface(brep, face(brep, left_offset)?)?;
        let right_surface = surface(brep, face(brep, right_offset)?)?;
        let (left_extended, _) = executive.get_create_extended_surface(k, brep, left_surface)?;
        let (right_extended, _) = executive.get_create_extended_surface(k, brep, right_surface)?;
        let (Some(left_new), Some(right_new)) = (
            surface_of(brep, left_extended)?.kept_sweep(),
            surface_of(brep, right_extended)?.kept_sweep(),
        ) else {
            return Ok(false);
        };
        for target in [left_new, right_new] {
            let (Some(motion), Some(target_source)) =
                (target.screw(), target.normal_offset_source())
            else {
                return Ok(false);
            };
            if motion.origin() != origin
                || motion.axis() != axis
                || motion.pitch() != pitch
                || target_source.points != source.points
                || target_source.parameters != source.parameters
            {
                return Ok(false);
            }
        }
        let Some([rail, trim_a, trim_b]) = build_meridian_separator(
            k,
            [left_new, right_new],
            radial,
            station,
            [a, b],
            tolerance * 0.5,
        )?
        else {
            return Ok(false);
        };
        let copy = rail.clone_for_evaluation()?;
        for ((off, original), (rail, trim)) in target_uses
            .into_iter()
            .zip(source_uses)
            .zip([(rail, trim_a), (copy, trim_b)])
        {
            let rail = store_curve(brep, rail)?;
            let trim = store_curve(brep, trim)?;
            Self::replace_edge_curves_in(
                k,
                brep,
                off,
                Some(rail),
                Some(trim),
                Some(original),
                KeepOld::Decided(false),
                false,
                None,
            )?;
            let edge = brep
                .edgeuse_edge(off)?
                .ok_or(dangling("installed separator lost its edge"))?;
            let trim = brep
                .edgeuse_uv_trim_curve(off)?
                .ok_or(dangling("installed separator lost its trim"))?;
            if brep.edge_interval(edge)? != curve_of(brep, trim)?.natural_interval() {
                return Err(dangling("installed separator intervals disagree"));
            }
        }
        for edgeuse in source_uses {
            executive.note_mated_edgeuse(edgeuse)?;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod cap_meridian_tests {
    use super::*;
    #[test]
    fn both_cap_positions_follow_the_target_circle_on_the_same_meridian() {
        let c = Vec3::new(17.0, 13.0, -29.0);
        let before = (c, Vec3::Y, 3.0);
        for shift in [0.0, -0.125, 0.125] {
            let target = c + Vec3::Y * shift;
            let (r, p) =
                moved_cap_meridian(before, (target, -Vec3::Y, 3.25), c + Vec3::X * 3.0, 0.125)
                    .unwrap();
            assert_eq!(r, Vec3::X);
            assert_eq!(p, target + Vec3::X * 3.25);
        }
    }

    #[test]
    fn a_vertex_outside_the_source_circle_zone_has_no_transferred_azimuth() {
        let tol = 0.125;
        let c = (Vec3::ZERO, Vec3::Z, 4.0);
        for (error, fits) in [(0.015625, true), (0.03125, true), (0.0625, false)] {
            for p in [
                Vec3::new(4.0 + error, 0.0, 0.0),
                Vec3::new(4.0, 0.0, -error),
            ] {
                assert_eq!(moved_cap_meridian(c, c, p, tol).is_some(), fits);
            }
        }
        assert!(moved_cap_meridian(c, c, Vec3::Z, tol).is_none());
    }

    #[test]
    fn an_unrelated_shift_or_tilt_does_not_transfer_a_meridian() {
        let tol = 0.125;
        let c = (Vec3::ZERO, Vec3::Z, 4.0);
        let p = Vec3::X * 4.0;
        for (shift, fits) in [(0.0078125, true), (0.015625, true), (0.03125, false)] {
            assert_eq!(
                moved_cap_meridian(c, (Vec3::Y * shift, Vec3::Z, 4.0), p, tol).is_some(),
                fits
            );
        }
        assert!(moved_cap_meridian(c, (Vec3::ZERO, Vec3::X, 4.0), p, tol).is_none());
    }
}
