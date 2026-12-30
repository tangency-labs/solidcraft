//! The long edges of a thin wall's top, for a round along it: which of them lie open beside the
//! solids the wall is built against, and the radius that rounds the top from side to side
//! ([`cad_geom::wall_top`]), asked of the kernel that holds each body.

use cad_geom::wall_top::{TopEdgeRun, TopLine, full_round_radii, top_edge_lie};
use solidcraft_kernel_api::eval::{CurveEval, RecordEval};
use solidcraft_kernel_api::record::Vec3;

pub use cad_geom::wall_top::TopEdgeLie;

use crate::{Body, KernelError, PointClass, Result, record_eval};

/// A long edge of a wall, between one of its sides and its top.
#[derive(Clone, Copy, Debug)]
pub struct TopEdge {
    /// The edge, in the wall's edge order.
    pub edge: usize,
    /// The faces it lies between.
    pub side: usize,
    pub top: usize,
    pub middle: Vec3,
    pub lie: TopEdgeLie,
}

/// Where a curved edge is looked at, evenly spread between its ends.
const STATIONS: usize = 32;

/// The points at the given places of `edge`, from 0 at its start to 1 at its end.
fn points_on(wall: &Body, edge: usize, places: impl Iterator<Item = f64>) -> Result<Vec<Vec3>> {
    let unread = || KernelError::Failed("a wall's top edge has no curve to read".into());
    let exact = wall.edge_exact(edge).ok_or_else(unread)?;
    let curve = record_eval().curve(exact.parameters()).map_err(|_| unread())?;
    let [from, to] = exact.interval;
    places.map(|at| curve.point(from + (to - from) * at).ok_or_else(unread)).collect()
}

/// The edges of `wall` between its faces `sides` and `top`, each with how it lies to `solids`
/// within `step` of it ([`TopEdgeLie`]). Mesh and surface bodies among `solids` are passed over.
///
/// # Errors
/// A mesh for the wall, or an edge or a solid the kernel cannot read.
pub fn wall_top_edges(wall: &Body, sides: &[usize], top: &[usize], solids: &[&Body], step: f64) -> Result<Vec<TopEdge>> {
    let mut asked: Vec<_> = solids.iter().filter(|b| !b.is_mesh() && !b.is_surface()).map(|b| b.queries()).collect();
    let topology = wall.topology();
    let mut found = Vec::new();
    for edge in 0..topology.edge_count() {
        let Some([a, b]) = topology.edge_face_pair(edge).map(|pair| pair.map(|f| f as usize)) else { continue };
        let (top, side) = match () {
            () if top.contains(&a) && sides.contains(&b) => (a, b),
            () if top.contains(&b) && sides.contains(&a) => (b, a),
            () => continue,
        };
        let flat = [wall.face_plane_normal(top)?, wall.face_plane_normal(side)?];
        let run = if let ([Some(up), Some(out)], Some(_)) = (flat, wall.edge_line(edge)) {
            let ends = points_on(wall, edge, [0.0, 1.0].into_iter())?;
            let [from, to] = ends.as_slice() else { continue };
            TopEdgeRun::Straight { ends: [*from, *to], normals: [up.value.into(), out.value.into()] }
        } else {
            let points = points_on(wall, edge, (0..STATIONS).map(|i| (i as f64 + 0.5) / STATIONS as f64))?;
            let asked: Vec<_> = points.iter().flat_map(|&p| [(top, p), (side, p)]).collect();
            let normals = wall.face_normals_at(&asked)?;
            let stations = points.iter().zip(normals.chunks(2)).filter_map(|(&p, n)| match n {
                [Some(up), Some(out)] => Some((p, [*up, *out])),
                _ => None,
            });
            TopEdgeRun::Stations(stations.collect())
        };
        let asked = std::cell::RefCell::new(&mut asked);
        let lie = top_edge_lie(
            &run,
            step,
            |from, along| {
                let mut hits = Vec::new();
                for solid in asked.borrow_mut().iter_mut() {
                    hits.extend(solid.face_hits_by_ray(from.into(), along.into())?.into_iter().map(|hit| hit.distance));
                }
                Ok::<_, KernelError>(hits)
            },
            |p| {
                for solid in asked.borrow_mut().iter_mut() {
                    if solid.classify_point(p)? != PointClass::Outside {
                        return Ok(true);
                    }
                }
                Ok(false)
            },
        )?;
        let middle = crate::picks::edge_middle(wall, edge)?;
        let middle = middle.ok_or_else(|| KernelError::Failed("a wall's top edge has no middle".into()))?;
        found.push(TopEdge { edge, side, top, middle, lie });
    }
    Ok(found)
}

/// For each of `edges` of `wall` ([`wall_top_edges`]), the radius of the round tangent to its
/// side, the top and the side facing it across the top ([`full_round_radii`]). `None` where those
/// faces are not flat, or the top is not as wide all along the edge.
///
/// # Errors
/// An edge or a face the kernel cannot read.
pub fn wall_full_round_radii(wall: &Body, edges: &[TopEdge]) -> Result<Vec<Option<f64>>> {
    let mut radii = vec![None; edges.len()];
    let mut tops: Vec<usize> = edges.iter().map(|e| e.top).collect();
    tops.sort_unstable();
    tops.dedup();
    for top in tops {
        let Some(up) = wall.face_plane_normal(top)? else { continue };
        let (mut of, mut lines) = (Vec::new(), Vec::new());
        for (i, edge) in edges.iter().enumerate().filter(|(_, e)| e.top == top) {
            let (Some(side), Some(_)) = (wall.face_plane_normal(edge.side)?, wall.edge_line(edge.edge)) else { continue };
            if let [from, to] = points_on(wall, edge.edge, [0.0, 1.0].into_iter())?.as_slice() {
                of.push(i);
                lines.push(TopLine { ends: [*from, *to], side: side.value.into() });
            }
        }
        for (i, radius) in of.into_iter().zip(full_round_radii(up.value.into(), &lines)) {
            if let Some(slot) = radii.get_mut(i) {
                *slot = radius;
            }
        }
    }
    Ok(radii)
}
