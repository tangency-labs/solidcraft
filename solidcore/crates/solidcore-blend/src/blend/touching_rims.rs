//! (not upstream) The rims of openings that only touch each other, planned so that each rim is
//! blended in a turn of its own.
//!
//! Upstream: none (SolidCraft #46361). Two bores through a plate whose cylinders touch along a
//! ruling: their rims on the plate's top `F` meet at one point `V`, and `F` narrows to a point
//! there from both sides. Each rim passes `V` tangent to the other, so the four edges at `V` lie
//! along one line, all on `F`, and a tangent chain of either rim takes in the other. Asked
//! together their blends overlap beside `V`, where no corner can be made.
//!
//! Each rim alone is an ordinary blend, which runs out into the other bore. A blend of a convex
//! edge only takes material off, and it is measured on `F` and its own wall: neither face is
//! moved by the other rim's blend, which only takes a piece of them away. So what the two take
//! off together is what each takes off alone, and they can be built one after the other. The
//! second ends on the first where their surfaces cross.
//!
//! | Rust     | What                                                        |
//! |----------|-------------------------------------------------------------|
//! | [`plan`] | the turn each picked edge is built in, where such rims touch |
//!
//! **What is planned.** Two picked edges touch at a common vertex where both are convex, they
//! share one face, they leave the vertex along one line (either way), and the walls on their
//! other sides are two faces whose outward normals are opposite there. Two edges of one rim that
//! run on into each other over two walls (a slot's straight side and its round end) have one
//! outward normal there, and stay together.
//!
//! **The turns.** Edges that meet at a vertex without touching so are one rim, where they share a
//! face. Two that share none lie across the touch from each other, where the rims part `F` in two
//! (three bores that each touch the two others), and each wall with it. They are one rim where
//! the faces beside the one have the outward normals of those beside the other there: the wall of
//! the other bore has the opposite one. Each rim takes the first turn that no rim it touches has, in
//! the order of the picks. Where a rim touches itself, nothing is planned. Nor where one that
//! touches another does not close: each of its edges has to end in another picked edge of it, or
//! at a touch where no edge of it is left unpicked (between three bores through the plate a
//! prism stands apart, and each rim's piece on it ends at the prism's corners). A piece of a rim
//! is no rim, and neither is an outer edge of the plate that a bore touches.

use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{rad_to_deg, Vec3};
use crate::query::api_queries::face_normal_at_vertex;
use crate::topology::face::p2::outer_faceuse;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// The outward normal of `f` at `v`; `None` for a face with no one outer side.
fn outward_at(k: &Kernel, b: &mut Brep, v: VertexId, f: FaceId) -> Result<Option<Vec3>> {
    let Some(outer) = outer_faceuse(b, f)? else {
        return Ok(None);
    };
    Ok(Some(face_normal_at_vertex(k, b, v, f, outer)?.value))
}

/// Whether the convex edges `e` and `f`, with the faces `fe` and `ff` beside them, only touch at
/// their common vertex `v` (module docs, "What is planned").
fn touch_at(
    k: &Kernel,
    b: &mut Brep,
    v: VertexId,
    [e, f]: [EdgeId; 2],
    [fe, ff]: [&[FaceId]; 2],
    tangent: f64,
) -> Result<bool> {
    let (&[e0, e1], &[f0, f1]) = (fe, ff) else {
        return Ok(false);
    };
    let walls = match (e0 == f0, e0 == f1, e1 == f0, e1 == f1) {
        (true, false, false, false) => [e1, f1],
        (false, true, false, false) => [e1, f0],
        (false, false, true, false) => [e0, f1],
        (false, false, false, true) => [e0, f0],
        _ => return Ok(false),
    };
    let most = rad_to_deg(tangent);
    // leaving the vertex along one line, whichever way: on, or back beside each other
    let along = vertex::are_edges_tangent(k, b, v, e, f, most)?
        || !vertex::are_edges_tangent(k, b, v, e, f, 180.0 - most)?;
    if !along {
        return Ok(false);
    }
    let [Some(one), Some(other)] = [
        outward_at(k, b, v, walls[0])?,
        outward_at(k, b, v, walls[1])?,
    ] else {
        return Ok(false);
    };
    Ok(one.angle_between(-other).is_ok_and(|a| a < tangent))
}

/// Whether two edges that share no face, with the faces `fe` and `ff` beside them, are of one rim
/// at their common vertex `v`: the faces beside both have the same outward normals there (module
/// docs, "The turns").
fn one_rim_across(
    k: &Kernel,
    b: &mut Brep,
    v: VertexId,
    [fe, ff]: [&[FaceId]; 2],
    tangent: f64,
) -> Result<bool> {
    let (&[e0, e1], &[f0, f1]) = (fe, ff) else {
        return Ok(false);
    };
    let mut normals = Vec::with_capacity(4);
    for f in [e0, e1, f0, f1] {
        normals.push(outward_at(k, b, v, f)?);
    }
    let &[Some(a), Some(c), Some(p), Some(q)] = normals.as_slice() else {
        return Ok(false);
    };
    let same = |x: Vec3, y: Vec3| x.angle_between(y).is_ok_and(|a| a < tangent);
    Ok((same(a, p) && same(c, q)) || (same(a, q) && same(c, p)))
}

/// Whether the edge `e`, with the faces `fe` beside it, goes on past its vertex `v` in an edge of
/// its own rim that is not among `picked`.
fn goes_on_unpicked(
    k: &Kernel,
    b: &mut Brep,
    v: VertexId,
    (e, fe): (EdgeId, &[FaceId]),
    picked: &[EdgeId],
    tangent: f64,
) -> Result<bool> {
    for g in vertex::edges(b, v, None)? {
        if picked.contains(&g) {
            continue;
        }
        let fg = edge::faces(b, g, None)?;
        let own = if fe.iter().any(|f| fg.contains(f)) {
            vertex::are_edges_tangent(k, b, v, e, g, rad_to_deg(tangent))?
                && !touch_at(k, b, v, [e, g], [fe, &fg], tangent)?
        } else {
            one_rim_across(k, b, v, [fe, &fg], tangent)?
        };
        if own {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The turn each of the edges `picked` is blended in, where rims among them only touch each other
/// (module docs); `tangent` the angle (radians) within which two directions are one. `None` where
/// no two touch, an edge of them is concave, or a rim that touches another touches itself or does
/// not close.
///
/// # Errors
/// Cancellation, and failures reading the B-rep or classifying an edge's convexity.
pub fn plan(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    tangent: f64,
) -> Result<Option<Vec<usize>>> {
    let (mut ends, mut faces) = (Vec::new(), Vec::new());
    for &e in picked {
        let (start, end) = edge::start_end_vertices(b, e)?;
        ends.push([start, end.filter(|_| end != start)]);
        faces.push(edge::faces(b, e, None)?);
    }
    let mut rim: Vec<usize> = (0..picked.len()).collect();
    let mut touching: Vec<[usize; 2]> = Vec::new();
    // the ends at which a picked edge meets another of its own rim
    let mut meeting: Vec<(usize, VertexId)> = Vec::new();
    // and those at which it touches one of another rim
    let mut touched: Vec<(usize, VertexId)> = Vec::new();
    for (i, (&e, (at, fe))) in picked.iter().zip(ends.iter().zip(&faces)).enumerate() {
        for (j, (&f, (to, ff))) in picked
            .iter()
            .zip(ends.iter().zip(&faces))
            .enumerate()
            .skip(i + 1)
        {
            // no face of both: across the touch from each other
            let across = !fe.iter().any(|g| ff.contains(g));
            let (mut touch, mut meet) = (false, false);
            for v in at.iter().flatten().filter(|&v| to.contains(&Some(*v))) {
                if across {
                    if !one_rim_across(k, b, *v, [fe, ff], tangent)? {
                        continue;
                    }
                    meet = true;
                    meeting.extend([(i, *v), (j, *v)]);
                } else if touch_at(k, b, *v, [e, f], [fe, ff], tangent)? {
                    touch = true;
                    touched.extend([(i, *v), (j, *v)]);
                } else {
                    meet = true;
                    meeting.extend([(i, *v), (j, *v)]);
                }
            }
            if touch {
                touching.push([i, j]);
            }
            if meet {
                let [from, to] = [rim.get(j).copied(), rim.get(i).copied()];
                for r in &mut rim {
                    if Some(*r) == from {
                        *r = to.unwrap_or(*r);
                    }
                }
            }
        }
    }
    let rim_of = |i: usize| rim.get(i).copied().unwrap_or(i);
    if touching.is_empty() || touching.iter().any(|&[i, j]| rim_of(i) == rim_of(j)) {
        return Ok(None);
    }
    for &e in picked {
        if is_concave_edge(k, b, e)? {
            return Ok(None);
        }
    }
    for (i, ((&e, fe), at)) in picked.iter().zip(&faces).zip(&ends).enumerate() {
        // an edge that is a rim by itself has no second end
        let [Some(start), Some(end)] = *at else {
            continue;
        };
        let own = rim_of(i);
        if !(touching.iter()).any(|&[a, z]| rim_of(a) == own || rim_of(z) == own) {
            continue;
        }
        for v in [start, end] {
            if meeting.contains(&(i, v)) {
                continue;
            }
            if !touched.contains(&(i, v)) || goes_on_unpicked(k, b, v, (e, fe), picked, tangent)? {
                return Ok(None);
            }
        }
    }
    let mut turn_of_rim: Vec<Option<usize>> = vec![None; picked.len()];
    for i in 0..picked.len() {
        let own = rim_of(i);
        if turn_of_rim.get(own).copied().flatten().is_some() {
            continue;
        }
        let taken: Vec<usize> = touching
            .iter()
            .filter_map(|&[a, z]| match (rim_of(a) == own, rim_of(z) == own) {
                (true, false) => turn_of_rim.get(rim_of(z)).copied().flatten(),
                (false, true) => turn_of_rim.get(rim_of(a)).copied().flatten(),
                _ => None,
            })
            .collect();
        // one more turn than are taken, so one is free
        let free = (0..=taken.len()).find(|t| !taken.contains(t));
        if let Some(slot) = turn_of_rim.get_mut(own) {
            *slot = free;
        }
    }
    Ok((0..picked.len())
        .map(|i| turn_of_rim.get(rim_of(i)).copied().flatten())
        .collect())
}
