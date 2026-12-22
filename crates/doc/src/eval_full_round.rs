//! A full round on the end of a prism. The two sides need not meet the end at
//! right angles. At half their separation the two rounds have the same axis:
//! the intersection of the sides' midplane with the inward offset of the end.
//! They meet at their common tangency to the end and leave no flat strip.

use super::*;
use kernel::history::FaceOrigin;
use kernel::midsurface::{OutwardPlane, facing_planes};

fn pick_order() -> DocError {
    DocError::Invalid("a full round needs three distinct flat faces of one solid in order: a side, the end to round and the parallel side".into())
}

fn prism() -> DocError {
    DocError::Invalid("a full round needs a four-edged end between parallel sides, with flat caps square to the two edges to round".into())
}

/// The two edges of the selected end shared with the selected sides and the
/// current automatic radius. Work entirely from the unrounded solid.
fn section(body: &Body, left: usize, middle: usize, right: usize) -> Result<([Vec3; 2], f64)> {
    let topo = body.topology();
    let loops = topo.face_edge_loops(middle).ok_or_else(prism)?;
    let [ring] = loops.as_slice() else { return Err(prism()) };
    if ring.len() != 4 || topo.face_loops(middle).is_none_or(|loops| loops.len() != 1) || body.planar_face(middle).is_none() {
        return Err(prism());
    }
    let mut sides = [None, None];
    let mut caps = Vec::new();
    for &(edge, _) in ring {
        let edge = edge as usize;
        let [a, b] = topo.edge_face_pair(edge).ok_or_else(prism)?;
        let other = if a as usize == middle { b as usize } else { a as usize };
        body.edge_line(edge).ok_or_else(prism)?;
        if let Some(slot) = [left, right].iter().position(|&i| i == other) {
            if sides[slot].replace(edge).is_some() {
                return Err(prism());
            }
        } else {
            caps.push(other);
        }
    }
    let [Some(a), Some(b)] = sides else { return Err(prism()) };
    let [top, bottom] = caps.as_slice() else { return Err(prism()) };
    if top == bottom {
        return Err(prism());
    }
    for edge in [a, b] {
        let line = body.edge_line(edge).ok_or_else(prism)?;
        for &cap in &caps {
            if body.face_square_level(cap, line.direction, line.start)?.is_none() {
                return Err(prism());
            }
        }
    }
    let wall = |face, edge| -> Result<_> {
        let plane = body.planar_face(face).ok_or_else(pick_order)?;
        let p = kernel::edge_middle(body, edge)?.ok_or_else(prism)?;
        Ok((p, OutwardPlane { point: p.into(), outward: plane.normal().into() }))
    };
    let (pa, side_a) = wall(left, a)?;
    let (pb, side_b) = wall(right, b)?;
    let reach = body.exact_bounds()?.diagonal();
    let pair = facing_planes(&side_a, &side_b, [reach; 2]).map_err(|_| prism())?.ok_or_else(prism)?;
    let radius = cad_geom::interval::Interval { lo: 0.0, hi: pair.thickness }.midpoint();
    Ok(([pa, pb], radius))
}

pub(super) fn apply(st: &mut ModelState, f: &Feature) -> Result<()> {
    let FeatureKind::Fillet { faces, edges, radius, body, fit, corner, setbacks, tangent_chain, edge_radii, turn, overflow, .. } = &f.kind else {
        return Err(pick_order());
    };
    let [first, end, last] = faces.as_slice() else { return Err(pick_order()) };
    if !edges.is_empty()
        || !radius.is_empty()
        || !fit.is_exact()
        || !corner.is_rolling()
        || !setbacks.is_empty()
        || *tangent_chain
        || !edge_radii.is_empty()
        || !turn.is_mitre()
        || *overflow != crate::FilletOverflow::NEW
    {
        return Err(DocError::Invalid("a full round takes only its three faces. The sides set its radius".into()));
    }
    let (ti, left) = fillet_face(st, f, body, 0, first)?;
    let (mi, middle) = fillet_face(st, f, body, 1, end)?;
    let (ri, right) = fillet_face(st, f, body, 2, last)?;
    let mb = st.bodies.get(ti).ok_or_else(pick_order)?;
    if ti != mi || ti != ri || left == right || left == middle || right == middle || mb.sheet || !mb.body.is_manifold_solid()? {
        return Err(pick_order());
    }
    let (points, radius) = section(&mb.body, left, middle, right)?;
    let (built, gone) = kernel::fillet_removing(&mb.body, &points, radius, kernel::FilletTurn::Mitre)?;
    // Reject a partial blend, an overflow that took a side, or a concave
    // corner where the two rounds leave the selected end in place.
    let history = built.history().ok_or_else(prism)?;
    let kept = |face| history.faces.iter().any(|entry| entry.origins.contains(&FaceOrigin::Face { operand: 0, face }));
    if !gone.is_empty() || kept(middle) || !kept(left) || !kept(right) {
        return Err(DocError::Invalid("the full round must replace the whole end and leave both sides".into()));
    }
    let next = mb.remade(Traced::step(built.with_preserved_planar_sources(&mb.body)?, &[&mb.traced()]));
    *st.bodies.get_mut(ti).ok_or_else(pick_order)? = next;
    st.blend_edges.insert(f.id, points.to_vec());
    st.fitted.insert(f.id, vec![radius; 2]);
    Ok(())
}
