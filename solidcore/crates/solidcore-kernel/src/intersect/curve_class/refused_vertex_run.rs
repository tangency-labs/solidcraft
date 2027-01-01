//! Not upstream (tangency-labs/solidcraft#32350): a blend's rail that runs along an edge
//! meets the edge's vertices on the way, or does not run along the edge.
//!
//! Upstream: none.
//!
//! | Rust                   | Upstream |
//! |------------------------|----------|
//! | `settle_runs` (crate)  | none     |
//!
//! While a blend's rail is cut into a face, the face's vertices and its edges are met at
//! two different distances. A vertex is met within the body's intersection tolerance only
//! (2e-5 on a body at the default tolerance; `IntersectVertices` in
//! [`CurveClassification`]). An edge is met within the sum of the rail's tolerance and its
//! own, and a rail carries the blend's allowance (4e-5), as does an edge an earlier blend
//! left: 8e-5 together. So a rail between 2e-5 and 8e-5 from a hole's rim ran along the
//! rim and passed the vertex the rim starts and ends at without meeting it. The imprint
//! split the rim where the rail starts and nowhere at the vertex, the pieces closed no
//! loop, and the blend was refused because its trim leaked.
//!
//! The vertex is on the edge, so one answer holds for both, by the coincidence rule
//! ([`coincidence_tol_3d`](crate::geom::tol::coincidence_tol_3d): two places are one within
//! the larger of the two tolerances, not within their sum):
//! - the vertex is within that distance of the rail: the two are one place, and the rail
//!   meets the vertex there. The narrow face between the rail and the edge closes up, as it
//!   does where it is narrower than the body's tolerance; kept, it would be a face between
//!   two edges that coincide, which the face check refuses;
//! - the rail is proved farther than that from the whole edge
//!   ([`NativeSupport::disjoint`], a bound over both curves, never samples): the runs are no
//!   contact and are dropped. The narrow face is kept, as it is where it is wider than the
//!   two tolerances together.
//!
//! A run that ends part way along both curves is settled by the second case too. At the very
//! width of the two tolerances together rounding breaks the run into such pieces, and none of
//! them need end at the vertex (a ring of 8e-5 between circles of radius 11000).
//!
//! The runs are kept as the intersector reports them wherever this does not apply or
//! cannot be decided:
//! - outside a blend, or on a seam;
//! - the vertex was met, or the rail itself starts or ends where it passes the vertex, and no
//!   run ends part way;
//! - the rail starts or ends at one vertex of the edge and passes the other (a round's rail
//!   along the arc of a D-shaped hole, from the arc's own corner): that end is on the edge's
//!   vertex already, so settling only the other would read the two ends of one run by two
//!   distances;
//! - the edge is looser than the rail: its tolerance is the model's own (an imported
//!   edge's), not a blend's allowance;
//! - neither case above is proved.
//!
//! Deviations: not upstream.

use super::p1::{src_zone_tol_3d_of, CurveClassification};
use crate::curve::contact::NativeSupport;
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result};
use crate::geom::solution_array::{Solution, SolutionType};
use crate::geom::tol::{map_to_1d_on_curve, within_coincidence_tol};
use crate::intersect::curve_class::p9::BoundaryEdge;
use crate::intersect::point_class::{
    ClassGeometry, ClassObject, PointClassType, PointClassification,
};
use crate::kernel::Kernel;
use crate::math::BIG_DOUBLE;
use crate::topology::vertex::corner::xsect_tol_3d_of_brep;

/// A vertex of an edge that a run along the edge ends at and the classified curve did not
/// meet.
struct Refused<O> {
    vertex: O,
    /// The curve's parameter where the run ends at the vertex.
    at: f64,
    /// The vertex's distance from the curve there.
    gap: f64,
    /// Whether the two are one place.
    one_place: bool,
}

/// What the ends of the runs along an edge show.
struct RunEnds<O> {
    /// The edge's vertices the runs end at and the classified curve did not meet, each once.
    refused: Vec<Refused<O>>,
    /// Whether a run ends part way along both curves.
    part_way: bool,
    /// Whether a run ends at an end of the classified curve and a vertex of the edge.
    from_vertex: bool,
}

/// Settles the runs among `solutions` (the classified curve `source` on `edge`) that pass a
/// vertex the curve did not meet, or end part way along both curves (see the module docs):
/// meets the vertex, or drops the runs.
/// The face's vertices are classified before its edges, so a vertex the curve met is in the
/// classification already.
///
/// # Errors
///
/// Those of the curves' evaluations, of the topology reads and of the insertion.
pub(crate) fn settle_runs<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    cc: &mut CurveClassification<O>,
    source: &Curve,
    edge: &BoundaryEdge<O>,
    solutions: &mut Vec<Solution<O>>,
) -> Result<()> {
    let source_zone = src_zone_tol_3d_of(k, Some(&*cc));
    // (written so that a NaN tolerance settles nothing)
    let blend_allowance = edge.zone_tol_3d <= source_zone;
    if !cc.doing_fillets() || edge.seam.is_some() || !blend_allowance {
        return Ok(());
    }
    let RunEnds {
        refused,
        part_way,
        from_vertex,
    } = run_ends(k, geometry, cc, source, source_zone, edge, solutions)?;
    if refused.is_empty() && !part_way || !refused.is_empty() && from_vertex {
        return Ok(());
    }
    if !refused.is_empty() && refused.iter().all(|r| r.one_place) {
        for r in &refused {
            let mut pc = PointClassification::new(source_zone);
            pc.set_class_object(PointClassType::Vertex, Some(r.vertex));
            pc.set_gap_3d(r.gap);
            pc.set_src_zone_tol_3d(source_zone);
            pc.set_pre_snap_param(r.at);
            cc.insert_point_class(k, geometry, &pc, r.at, BIG_DOUBLE, false)?;
        }
        return Ok(());
    }
    let apart = NativeSupport::curve(source, &cc.interval())
        .zip(
            geometry
                .curve(edge.curve)
                .and_then(|target| NativeSupport::curve(target, &edge.interval)),
        )
        .is_some_and(|(rail, rim)| rail.disjoint(k, source_zone, &rim, edge.zone_tol_3d));
    if apart {
        solutions.retain(|s| s.solution_type != SolutionType::RangeOfValues);
    }
    Ok(())
}

/// Where the runs among `solutions` end inside the classified interval: at vertices of `edge`
/// the classification has not met, or part way along the edge.
///
/// # Errors
///
/// Those of the curves' evaluations and of the topology reads.
fn run_ends<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    cc: &CurveClassification<O>,
    source: &Curve,
    source_zone: f64,
    edge: &BoundaryEdge<O>,
    solutions: &[Solution<O>],
) -> Result<RunEnds<O>> {
    let mut ends = RunEnds {
        refused: Vec::new(),
        part_way: false,
        from_vertex: false,
    };
    let (Some((brep, EntityRef::Edge(e))), Some(target)) = (
        geometry.topology_entity(edge.edge),
        geometry.curve(edge.curve),
    ) else {
        return Ok(ends);
    };
    // the distance the vertices were met within
    let reach = xsect_tol_3d_of_brep(k, brep);
    let (start, end) = crate::topology::edge::start_end_vertices(brep, e)?;
    for run in solutions {
        if run.solution_type != SolutionType::RangeOfValues {
            continue;
        }
        for run_end in [&run.start, &run.end] {
            let (at, on_edge) = (run_end.param(0)?, run_end.param(1)?);
            let near = map_to_1d_on_curve(k, reach, at, source)?;
            let at_curve_end = cc.interval().is_value_on_boundary(at, near).0;
            let near = map_to_1d_on_curve(k, reach, on_edge, target)?;
            let at_vertex = edge.interval.is_value_on_boundary(on_edge, near).0;
            if at_curve_end {
                ends.from_vertex |= at_vertex;
                continue;
            }
            ends.part_way |= !at_vertex;
            for (vertex, bound) in [(start, edge.interval.min()), (end, edge.interval.max())] {
                let Some(v) = vertex.filter(|_| (on_edge - bound).abs() <= near) else {
                    continue;
                };
                let Some(vertex) = geometry.topology_handle_in(brep, EntityRef::Vertex(v)) else {
                    continue;
                };
                let met = ends.refused.iter().any(|r| r.vertex == vertex)
                    || cc.intervals().iter().any(|ivl| {
                        [&ivl.start, &ivl.end]
                            .iter()
                            .any(|p| p.vertex_object() == Some(vertex))
                    });
                if met {
                    continue;
                }
                let record = brep.vertex(v)?;
                let point = source.evaluate_point(k, at)?;
                let gap = point.distance(record.point);
                let size = point.max_dimension().max(record.point.max_dimension());
                ends.refused.push(Refused {
                    vertex,
                    at,
                    gap,
                    one_place: within_coincidence_tol(k, gap, source_zone, edge.zone_tol_3d, size),
                });
            }
        }
    }
    Ok(ends)
}
