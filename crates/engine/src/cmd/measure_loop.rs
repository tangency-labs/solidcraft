//! The area inside picked edges of a body that make one closed, flat loop (#37717): an opening has
//! a boundary but no face to measure. The edges are joined by the vertices they share and their
//! exact curves are measured, never the display mesh.

use solidcraft_doc::{ModelBody, ModelState};
use solidcraft_geom::Seg2Geom;
use solidcraft_kernel::PlanarPiece;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2};

use crate::Sel;

/// Why several picked edges have no area inside them.
pub(super) const NOT_CLOSED: &str =
    "the picked edges don't make one closed loop, so there is no area inside them: pick every edge of the loop, and no other";
/// A closed loop with no plane through all of its edges.
pub(super) const NOT_FLAT: &str = "the picked edges make a loop that isn't flat, so there is no flat area inside them";
/// A flat loop whose curves the kernel doesn't give exactly.
const NOT_READ: &str = "the area inside the picked edges can't be found: one of them can't be read exactly";

/// The area (mm²) inside the picked edges, or why they have none. `None` where that isn't the
/// question: something else than edges is picked, or edges of several bodies or of a mesh.
pub(super) fn area(st: &ModelState, sels: &[Sel]) -> Option<Result<f64, &'static str>> {
    let (body, edges) = picked(st, sels)?;
    Some(outline(body, &edges).and_then(|(_, outline)| inside(&outline)))
}

/// The flat region inside the picked edges with its plane, as [`area`] measures it.
pub(super) fn region(st: &ModelState, sels: &[Sel]) -> Option<Result<(Plane, Region2), &'static str>> {
    let (body, edges) = picked(st, sels)?;
    Some(outline(body, &edges).map(|(plane, outer)| (plane, Region2 { outer, holes: Vec::new() })))
}

/// The one body the picked edges are of, and which they are.
fn picked<'a>(st: &'a ModelState, sels: &[Sel]) -> Option<(&'a ModelBody, Vec<usize>)> {
    let mut picked: Option<&str> = None;
    let mut edges = Vec::new();
    for sel in sels {
        let Sel::Edge { body, index, .. } = sel else { return None };
        if picked.is_some_and(|name| name != body.as_str()) {
            return None;
        }
        picked = Some(body.as_str());
        edges.push(*index);
    }
    let body = st.body(picked?).filter(|b| !b.body.is_mesh())?;
    Some((body, edges))
}

/// The loop the edges make, on its plane.
fn outline(body: &ModelBody, edges: &[usize]) -> Result<(Plane, Loop2), &'static str> {
    let topology = body.body.topology();
    let ends: Option<Vec<[u32; 2]>> = edges.iter().map(|&e| topology.edge_vertices(e)).collect();
    let ring = ends.and_then(|ends| ring(&ends)).ok_or(NOT_CLOSED)?;
    // The plane of a flat face that all the edges bound, else the one proved for their curves.
    let shared = edges.first().map(|&e| topology.edge_faces(e)).unwrap_or_default().into_iter();
    let plane: Plane = shared
        .filter(|f| edges.iter().all(|&e| topology.edge_faces(e).contains(f)))
        .find_map(|f| body.body.planar_face(f))
        .or_else(|| solidcraft_kernel::edge_wire_plane(&body.body, edges).ok().flatten())
        .ok_or(NOT_FLAT)?;
    let read = body.body.planar_edges(&plane, edges);
    let mut segs: Vec<Seg2> = Vec::new();
    for (at, forward) in ring {
        let pieces: &[PlanarPiece] = read.get(at).and_then(Option::as_deref).ok_or(NOT_READ)?;
        let along: Option<Vec<Vec<Seg2>>> = pieces.iter().map(crate::drawing_view::edge_piece_segs).collect();
        let along = along.ok_or(NOT_READ)?.concat();
        if forward {
            segs.extend(along);
        } else {
            segs.extend(along.iter().rev().map(Seg2::reversed));
        }
    }
    Ok((plane, Loop2 { segs }))
}

fn inside(outline: &Loop2) -> Result<f64, &'static str> {
    let signed = solidcraft_kernel::affine::loop_signed_area(outline).map_err(|_| NOT_READ)?;
    let area = signed.value.abs();
    // Very far from the origin rounding eats the figure: the kernel says by how much at most.
    if area.is_finite() && signed.bound <= 1e-6 * area { Ok(area) } else { Err(NOT_READ) }
}

/// The edges in order round the one closed loop they make, each with whether it is run from its
/// start: `None` unless every edge is in it and no vertex is passed twice.
fn ring(ends: &[[u32; 2]]) -> Option<Vec<(usize, bool)>> {
    let &[start, mut at] = ends.first()?;
    let mut left: Vec<usize> = (1..ends.len()).collect();
    let mut order = vec![(0, true)];
    let mut passed = std::collections::BTreeSet::from([start]);
    while at != start {
        if !passed.insert(at) {
            return None;
        }
        let next = left.iter().position(|&e| ends.get(e).is_some_and(|v| v.contains(&at)))?;
        let edge = left.swap_remove(next);
        let &[from, to] = ends.get(edge)?;
        order.push((edge, from == at));
        at = if from == at { to } else { from };
    }
    left.is_empty().then_some(order)
}

#[cfg(test)]
mod tests {
    use super::ring;

    #[test]
    fn edges_are_joined_into_one_loop_in_any_order_or_not_at_all() {
        assert_eq!(ring(&[[0, 1], [3, 0], [2, 1], [2, 3]]), Some(vec![(0, true), (2, false), (3, true), (1, true)]));
        assert_eq!(ring(&[[5, 5]]), Some(vec![(0, true)]), "a closed curve");
        assert_eq!(ring(&[[0, 1], [1, 0]]), Some(vec![(0, true), (1, true)]));
        // Open, a loop with an edge beside it, two loops, and two loops that touch at a vertex.
        assert_eq!(ring(&[[0, 1], [1, 2], [2, 3]]), None);
        assert_eq!(ring(&[[0, 1], [1, 2], [2, 0], [2, 3]]), None);
        assert_eq!(ring(&[[0, 1], [1, 0], [2, 3], [3, 2]]), None);
        assert_eq!(ring(&[[0, 1], [1, 2], [2, 0], [0, 3], [3, 4], [4, 0]]), None);
        assert_eq!(ring(&[]), None);
    }
}
