//! Flat faces a STEP file writes as B-spline surfaces (some programs write every plane as a
//! degree 1 x 1 patch), read as the planes they are. A cylinder or cone written so is already
//! recognised by the reader ([`solidcore_step`]); a plane is recognised here, on the record of a
//! solid that read whole, so whatever the reader repairs on spline faces is repaired first.

use solidcore_ops::pcurve::{EdgeUse, pcurves_within};
use solidcore_record::Vec3;
use solidcore_record::brep::{Brep, Loop, Surface};
use solidcore_step::topology::MIN_TOLERANCE;

/// `record` with each B-spline face that is proved flat ([`plane_of`]) on its plane: the same
/// faces, loops and edges in the same order, with new pcurves. A face whose loops have no pcurves
/// on the plane within the tolerances stays a spline. `None` when no face changes.
pub(super) fn with_planes(record: &Brep) -> Option<Brep> {
    let mut flat: Option<Brep> = None;
    for (i, face) in record.faces.iter().enumerate() {
        let Some(plane) = plane_of(&face.surface) else { continue };
        let uses: Option<Vec<Vec<EdgeUse<'_>>>> = face
            .loops
            .iter()
            .map(|l| match l {
                Loop::Edges { edges } => edges
                    .iter()
                    .map(|u| {
                        let edge = record.edges.get(u.edge as usize)?;
                        Some(EdgeUse {
                            edge: u.edge,
                            curve: edge.parameters(),
                            interval: edge.interval,
                            forward: u.forward,
                            tolerance: edge.tolerance,
                            given: None,
                        })
                    })
                    .collect(),
                Loop::Vertex { .. } => None,
            })
            .collect();
        let Some(uses) = uses else { continue };
        let Ok(pcurves) = pcurves_within(&plane, &uses, record.tolerance, None) else { continue };
        let Some(domain) = crate::sew::domain_of(&plane, &pcurves) else { continue };
        let Some(to) = flat.get_or_insert_with(|| record.clone()).faces.get_mut(i) else { continue };
        for (l, made) in to.loops.iter_mut().zip(pcurves) {
            if let Loop::Edges { edges } = l {
                for (u, pcurve) in edges.iter_mut().zip(made) {
                    u.pcurve = pcurve.into();
                }
            }
        }
        to.surface = plane;
        to.nurbs = None;
        to.domain = domain;
    }
    flat
}

/// The plane a B-spline surface is, facing as the surface does: every control point (weights all
/// one) within [`MIN_TOLERANCE`], the least tolerance a record has, of it, and the net nowhere
/// folded over ([`cad_geom::planar_shapes::flat_net`]), so the surface covers each point of the plane
/// once. `None` for any other surface.
pub(super) fn plane_of(surface: &Surface) -> Option<Surface> {
    let net: Vec<Vec<Vec3>> = match surface {
        Surface::Spline { points, .. } => points.iter().map(|row| row.iter().map(|p| Vec3::from(*p)).collect()).collect(),
        Surface::RationalSpline { homogeneous, .. } => {
            let &[_, _, _, w] = homogeneous.first()?.first()?;
            if !(w > 0.0) || homogeneous.iter().flatten().any(|h| h[3] != w) {
                return None;
            }
            homogeneous.iter().map(|row| row.iter().map(|&[x, y, z, _]| Vec3::new(x / w, y / w, z / w)).collect()).collect()
        }
        _ => return None,
    };
    let plane = cad_geom::planar_shapes::flat_net(&net, MIN_TOLERANCE)?;
    Some(Surface::Plane { origin: plane.origin.into(), u_axis: plane.x.into(), v_axis: plane.y.into() })
}
