//! Not upstream: a proto vertex that took in two points of one face of a B-rep on the two
//! sides of that face's seam lies on the seam, and gets a definition on the seam edge
//! ([`define_proto_vertices_on_seams`]).
//!
//! A proto vertex is one point (docs/booleans.md, "One point or two"). Near a tangent
//! touch its points are known only to the tolerance over the sine of the crossing angle,
//! so one proto vertex can take in, on a face that closes on itself across a seam edge, a
//! point just after the seam and a point just before it (their parameters more than half
//! the face's span apart). Both are on the same two objects, so they make one vertex
//! definition, at the first of them; the manager notes the second
//! ([`ProtoTopologyManager::note_seam_straddle`]). The one point they stand for is on both
//! sides of the seam, that is on the seam edge. Whether that edge gets a definition of its
//! own otherwise depends on accidents of the surface intersection (a short curve split at
//! the seam, or an isolated tangent point): without one the vertex is imprinted inside the
//! face at one of the two points, and the face's loop through it jumps a whole period.
//!
//! The definition added is the seam edge at the point nearest the proto vertex, paired
//! with the other B-rep's classification of the definition recomputed at that point (the
//! same edge, face or vertex there). It is added only when that point is within the proto
//! vertex's reach: no farther from the proto vertex than the farther of the two points
//! plus the length of the face's path between them that the seam crosses, plus the proto
//! vertex's tolerance. That path is taken as no longer than pi/2 times the chord between
//! the two points (an arc of a circle up to a half turn). Nothing is added when a
//! definition of the proto vertex already lies on a seam edge of that face or on one of
//! its vertices.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`define_proto_vertices_on_seams`] (super) | none (own design) |
//!
//! Deviations: not upstream at all; always on. No recursion.

use crate::error::{Result, SolidError};
use crate::geom::solution_array::SolutionObject;
use crate::intersect::point_class::{ClassObject, PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::max2;
use crate::topology::proto_topology::{ProtoTopologyManager, SeamStraddle};

use super::p1::IntersectorBrep;

const OP: &str = "boolean::topology_intersector::seam_straddle::define_proto_vertices_on_seams";

/// Gives every proto vertex of `mgr` noted as holding two points of one face across the
/// face's seam a definition on that seam edge (module docs).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a deleted definition; those of the topology reads and
/// of [`ProtoTopologyManager::add_vertex_definition_from_pcs`].
pub(super) fn define_proto_vertices_on_seams<O>(
    k: &Kernel,
    brep: &mut impl IntersectorBrep<O>,
    mgr: &mut ProtoTopologyManager<O>,
) -> Result<()>
where
    O: ClassObject + SolutionObject + Ord,
{
    let straddles = mgr.seam_straddles().to_vec();
    for straddle in straddles {
        k.check_cancelled(OP)?;
        // (a proto vertex combined away hands its notes to the one it joined)
        if mgr.proto_vertices().contains(&straddle.pv) {
            define_on_seam(k, brep, mgr, &straddle)?;
        }
    }
    Ok(())
}

/// The definition on the seam for one noted point.
fn define_on_seam<O>(
    k: &Kernel,
    brep: &mut impl IntersectorBrep<O>,
    mgr: &mut ProtoTopologyManager<O>,
    straddle: &SeamStraddle,
) -> Result<()>
where
    O: ClassObject + SolutionObject + Ord,
{
    let gone = || SolidError::invalid_input(OP, "proto vertex or definition is deleted");
    let SeamStraddle {
        pv,
        vd,
        side,
        point,
    } = *straddle;
    let other_side = if side == 1 { 2 } else { 1 };
    let (position, tolerance, vds) = {
        let p = mgr.proto_vertex(pv).ok_or_else(gone)?;
        (
            p.position(),
            p.raw_tolerance(),
            p.vertex_definitions().to_vec(),
        )
    };
    let (this, other, at) = {
        let d = mgr.vertex_def(vd).ok_or_else(gone)?;
        (
            *d.brep_point_classif(side),
            *d.brep_point_classif(other_side),
            d.position(),
        )
    };
    let Some(face) = this.object() else {
        return Ok(());
    };
    let seams = seam_edges(brep, face)?;

    // a definition already on the seam, or on one of its ends
    let mut on_edge_or_vertex = Vec::new();
    for id in vds {
        let pc = mgr
            .vertex_def(id)
            .ok_or_else(gone)?
            .brep_point_classif(side);
        if matches!(
            pc.point_class(),
            PointClassType::Edge | PointClassType::Vertex
        ) {
            on_edge_or_vertex.extend(pc.object());
        }
    }
    for &e in &seams {
        let start = brep.edge_start_vertex(e)?;
        let end = brep.edge_other_vertex(e, start)?;
        if on_edge_or_vertex
            .iter()
            .any(|&o| o == e || Some(o) == start || Some(o) == end)
        {
            return Ok(());
        }
    }

    let reach = std::f64::consts::FRAC_PI_2 * at.distance(point)
        + max2(at.distance(position), point.distance(position))
        + tolerance;
    // the seam point nearest the proto vertex, within its reach
    let mut best: Option<(f64, PointClassification<O>, crate::math::Point3)> = None;
    for &e in &seams {
        let mut pc = this;
        pc.set_class_object(PointClassType::Edge, Some(e));
        pc.unset_parameters();
        // (a point that does not drop onto the seam's curve is not on it)
        if pc.compute_point_parameters(k, &*brep, position).is_err() {
            continue;
        }
        let Ok(on_seam) = pc.find_obj_point_3d(k, &*brep) else {
            continue;
        };
        let apart = on_seam.distance(position);
        // (a NaN distance is no evidence of one point)
        if apart <= reach && best.as_ref().is_none_or(|(d, _, _)| apart < *d) {
            best = Some((apart, pc, on_seam));
        }
    }
    let Some((_, mut on_seam, seam_point)) = best else {
        return Ok(());
    };
    let mut other = other;
    other.unset_parameters();
    // (the other B-rep's object does not reach the seam point: no definition)
    if other
        .compute_point_parameters(k, &*brep, seam_point)
        .is_err()
    {
        return Ok(());
    }
    let (pc1, pc2) = if side == 1 {
        (&mut on_seam, &mut other)
    } else {
        (&mut other, &mut on_seam)
    };
    mgr.add_vertex_definition_from_pcs(k, &*brep, pv, pc1, pc2)?;
    Ok(())
}

/// The edges of `face` both of whose uses lie on it (its seams).
fn seam_edges<O>(brep: &impl IntersectorBrep<O>, face: O) -> Result<Vec<O>>
where
    O: ClassObject + SolutionObject + Ord,
{
    let mut seams = Vec::new();
    for e in brep.face_edges(face)? {
        let uses = brep.edge_use_faces(e)?;
        if uses.iter().filter(|f| **f == Some(face)).count() >= 2 && !seams.contains(&e) {
            seams.push(e);
        }
    }
    Ok(seams)
}
