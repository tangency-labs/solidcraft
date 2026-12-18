//! Not upstream: a convex blend whose bands swallow small faces whole, built as the blend of the
//! part with those faces taken out.
//!
//! Where a round or chamfer is asked on two or more edges of one face (a narrow strip between
//! two picked edges, a small corner cut whose top and both uprights are picked) and is wider than
//! that face, the face lies wholly in what the blend takes off: the ball rolls off it onto the
//! faces beyond. The executives refuse that (the bands overlap, a corner is not built). Built as
//! a rolling ball would leave it, the result is the blend of the part as if the face were not
//! there:
//!
//! 1. the faces with two or more picked edges are taken out and their neighbours extended to
//!    meet ([`crate::trim::remove_extending_neighbours`], Delete Face's heal);
//! 2. on that part, the picked edges that were not on those faces (found again through their
//!    middles) and the new edges where two faces across picked edges of them now meet are
//!    blended, as asked;
//! 3. the result is the answer only where it lies wholly within the part as it was: what the
//!    heal added is all taken off again, so the swallowed faces are gone in the blend, not
//!    put back by the heal. Anything else leaves the refusal standing.
//!
//! Every face is the kernel's own (the heal's extensions, the blend's surfaces); nothing here
//! computes geometry.

use std::collections::BTreeSet;

use solidcore::blend::past_opening::edges_through;
use solidcore::topology::edge;
use solidcore::topology::topology_traverser::face_edges;
use solidcore::Vec3;

use super::{blend_impl_in, edge_point, Blend, BlendOptions, Blended, Corners, InTurn};
use crate::history::FaceOrigin;
use crate::session::with_body;
use crate::{Body, BooleanOp, Error, Result};

/// The share of the part's box diagonal, cubed, that the blend may leave outside the part as it
/// was and still be taken as lying within it: what a boolean of two coincident faces leaves.
const OUTSIDE: f64 = 1e-12;

/// The convex blend `kind` of `each` (one size) on the edges at `edges` of `body` (through
/// `order`), refused where its bands swallow a face with two or more of the edges, built as the
/// module says. `body` takes the result; the faces the blend made, by index in its face list.
/// `None`, `body` untouched, where no face has two picked edges, the heal or the blend gives
/// nothing, or the blend does not lie within the part.
///
/// # Errors
/// The blend's cancellation, the session running out of fuel, and [`Error::ChangedMeanwhile`]
/// where `body` changed while this was built.
pub(super) fn blend_consuming_faces(
    body: &Body,
    order: Option<&crate::Order>,
    kind: Blend,
    edges: &[usize],
    each: &[f64],
    options: BlendOptions,
) -> Result<Option<Vec<usize>>> {
    let Some(&size) = each.first() else {
        return Ok(None);
    };
    if each.iter().any(|&r| r != size) || !matches!(kind, Blend::Round | Blend::Chamfer) {
        return Ok(None);
    }
    let (snapshot, copied_order, seen) = if let Some(o) = order {
        let (copy, mapped, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(mapped), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    };
    let (_, record_order) = snapshot.to_record()?;
    let planned = with_body("blend_consuming_faces", &snapshot, |k, b| {
        let edge_order = copied_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let mut picked = Vec::with_capacity(edges.len());
        for &i in edges {
            match edge_order.get(i) {
                Some(&e) if b.edge_list().contains(&e) => picked.push(e),
                _ => return Ok(Ok(None)),
            }
        }
        // convex edges only: a blend that adds material is not one a heal's fill is taken off by
        for &e in &picked {
            if solidcore::blend::fillet_solver::p5::is_concave_edge(k, b, e)? {
                return Ok(Ok(None));
            }
        }
        // the faces with two or more picked edges, and the faces across those edges
        let mut swallowed = BTreeSet::new();
        for &e in &picked {
            for f in edge::faces(b, e, None)? {
                let on = face_edges(b, f)?
                    .into_iter()
                    .filter(|x| picked.contains(x))
                    .count();
                if on >= 2 {
                    swallowed.insert(f);
                }
            }
        }
        if swallowed.is_empty() {
            return Ok(Ok(None));
        }
        let mut beyond = BTreeSet::new();
        let mut mids = Vec::new();
        for &e in &picked {
            let faces = edge::faces(b, e, None)?;
            if faces.iter().any(|f| swallowed.contains(f)) {
                for f in faces {
                    if !swallowed.contains(&f) {
                        beyond.insert(f);
                    }
                }
            } else {
                match edge_point(k, b, e)? {
                    Some(p) => mids.push(p),
                    None => return Ok(Ok(None)),
                }
            }
        }
        let index = |f: &solidcore::FaceId| record_order.faces.iter().position(|g| g == f);
        let swallowed: Option<Vec<usize>> = swallowed.iter().map(index).collect();
        let beyond: Option<BTreeSet<usize>> = beyond.iter().map(index).collect();
        let (Some(swallowed), Some(beyond)) = (swallowed, beyond) else {
            return Ok(Ok(None));
        };
        let tolerance = solidcore::query::brep::calculate_bounding_box(
            k,
            &mut *b,
            solidcore::query::brep::BoundingBoxOptions::default(),
        )?
        .size()
        .length();
        Ok(Ok::<_, Error>(Some((swallowed, beyond, mids, tolerance))))
    })??;
    eprintln!("CONSUME planned {:?}", planned.as_ref().map(|p| (&p.0, &p.1, p.2.len())));
    let Some((swallowed, beyond, mids, part_size)) = planned else {
        return Ok(None);
    };
    if !(part_size > 0.0 && part_size.is_finite()) {
        return Ok(None);
    }
    let healed =
        match crate::trim::remove_extending_neighbours(&snapshot, &record_order, &swallowed) {
            Ok(Some(healed)) => healed,
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Ok(None) | Err(_) => return Ok(None),
        };
    let (healed, history) = healed;
    let (_, healed_order) = healed.to_record()?;
    // the edges to blend on the healed part: the picked edges kept, through their middles, and
    // the new edges between two faces that lay across picked edges of the swallowed faces
    let tolerance = (part_size * 1e-9).max(1e-9);
    let at = with_body("blend_consuming_faces", &healed, |k, b| {
        let mut at = BTreeSet::new();
        let native = b.edge_list().to_vec();
        let record_index = |e: solidcore::EdgeId| healed_order.edges.iter().position(|&n| n == e);
        for m in &mids {
            let through = edges_through(k, b, Vec3::new(m[0], m[1], m[2]), tolerance)?;
            if through.is_empty() {
                return Ok(Ok::<_, Error>(None));
            }
            for e in through {
                match record_index(e) {
                    Some(i) => {
                        at.insert(i);
                    }
                    None => return Ok(Ok(None)),
                }
            }
        }
        let from_beyond = |f: solidcore::FaceId| -> bool {
            healed_order
                .faces
                .iter()
                .position(|&g| g == f)
                .and_then(|i| history.faces.get(i))
                .is_some_and(|h| {
                    h.origins
                        .iter()
                        .any(|o| matches!(o, FaceOrigin::Face(x) if beyond.contains(x)))
                })
        };
        for e in native {
            let Some(i) = record_index(e) else {
                continue;
            };
            if !history.edges.get(i).is_some_and(Vec::is_empty) {
                continue;
            }
            let faces = edge::faces(b, e, None)?;
            if faces.len() == 2 && faces.iter().all(|&f| from_beyond(f)) {
                at.insert(i);
            }
        }
        Ok(Ok(Some(at.into_iter().collect::<Vec<usize>>())))
    })??;
    eprintln!("CONSUME at {at:?}");
    let Some(at) = at else {
        return Ok(None);
    };
    if at.is_empty() {
        return Ok(None);
    }
    let sizes = vec![size; at.len()];
    let made = match blend_impl_in(
        &healed,
        Some(&healed_order),
        kind,
        &at,
        &sizes,
        &[],
        &[],
        Corners::Filled,
        options,
        InTurn::Yes,
    ) {
        Ok(Blended { made, .. }) => made,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(e) => { eprintln!("CONSUME blend err {e:?}"); return Ok(None) }
    };
    // the blend within the part as it was: what the heal added all taken off again
    let outside =
        match crate::boolean::boolean(healed.copy()?, snapshot.copy()?, BooleanOp::Subtract) {
            Ok(None) => 0.0,
            Ok(Some(rest)) => rest.volume(1e-9)?,
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Err(_) => return Ok(None),
        };
    eprintln!("CONSUME outside {outside}");
    if !(outside.abs() <= OUTSIDE * part_size * part_size * part_size) {
        return Ok(None);
    }
    if !body.take_from_unchanged(&healed, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}
