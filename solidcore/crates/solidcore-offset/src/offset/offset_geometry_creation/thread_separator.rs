//! The physical split between two pieces of one offset screw flank.

use super::{
    b_spline_part, curve_of, dangling, store_curve, surface_of, ClassObject, KeepOld, OffsetBrep,
    OffsetExecutive, OffsetGeometryCreation, SolutionObject,
};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::Vec3;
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

impl OffsetGeometryCreation {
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
