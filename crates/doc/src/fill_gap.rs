//! Delete Face with the gap filled (#18129): the faces go, and a new face closes each hole they
//! leave, on the hole's own edges, so a solid stays a solid. The faces around stay as they are,
//! which is what sets it apart from healing: that extends them until they meet.

use std::collections::BTreeSet;

use cad_geom::vec_geom::Vec3Geom;
use cad_values::Vec3;
use solidcraft_kernel as kernel;
use solidcraft_kernel::query::Query;

use crate::lineage::Traced;
use crate::{DocError, ModelBody, Result};

/// `mb` without its faces `gone`, each hole they leave closed by a face of its own: the plane its
/// edges lie in, or a smooth surface through them where they lie in none.
///
/// # Errors
/// [`DocError::Invalid`] where a hole runs out at an edge that was open before, where its edges
/// touch, or where the faces that close the holes would run into the body or one another.
pub(crate) fn filled(mb: &ModelBody, gone: &[usize]) -> Result<Traced> {
    let left = Traced::step(kernel::remove_faces(&mb.body, gone)?, &[&mb.traced()]);
    let (near, touch) = (mb.body.size() * 1e-9, mb.body.size() * 1e-7);
    let runs_into = || {
        let why = "the hole these faces leave can't be filled, the new face would run into the rest of the body: turn on Heal, or leave it open";
        DocError::Invalid(format!("Delete Face: {why}"))
    };
    let edges = middles(&left.body);
    let open_before: Vec<Vec3> = middles(&mb.body).into_iter().filter_map(|(_, open, at)| open.then_some(at)).collect();
    let open: Vec<(usize, Vec3)> = edges.iter().filter(|(_, open, _)| *open).map(|(e, _, at)| (*e, *at)).collect();
    let was_open = |at: Vec3| open_before.iter().any(|p| p.dist(at) <= near);
    let mut done: BTreeSet<usize> = BTreeSet::new();
    let mut parts = Vec::new();
    for (edge, at) in &open {
        if was_open(*at) || done.contains(edge) {
            continue;
        }
        let rim = kernel::open_loop_of_edge(&left.body, *edge).ok_or_else(|| {
            DocError::Invalid("Delete Face: two holes these faces leave touch each other, so they can't be filled: fill them one at a time".into())
        })?;
        let picks: Vec<Vec3> = rim.iter().filter_map(|e| open.iter().find(|(o, _)| o == e).map(|(_, at)| *at)).collect();
        if picks.iter().any(|at| was_open(*at)) {
            return Err(DocError::Invalid(
                "Delete Face: the hole these faces leave runs out at the surface's own edge, so there is nothing to fill".into(),
            ));
        }
        let cap = kernel::patch_edges(&left.body, &picks)?;
        // an edge of the rest that lies in the new face (two rims of one flat face, one in the
        // other), or a face of the rest that lies on it (a boss's top, its side deleted alone)
        let others = edges.iter().filter(|(e, ..)| !rim.contains(e)).map(|(.., at)| *at);
        let others = others.chain((0..left.body.face_count()).filter_map(|f| left.body.point_inside_face(f).ok())).map(|at| (0, at.into()));
        if cap.closest_on_faces(&others.collect::<Vec<_>>())?.into_iter().flatten().any(|near| near.distance <= touch) {
            return Err(runs_into());
        }
        done.extend(rim);
        parts.push(Traced::step(cap, &[&left]));
    }
    if parts.is_empty() {
        return Ok(left);
    }
    parts.insert(0, left);
    let bodies: Vec<&kernel::Body> = parts.iter().map(|t| &t.body).collect();
    let sewn = kernel::stitch(&bodies, 0.0)?;
    // (a part that ran through itself before, as an import can, is not refused for that)
    if matches!(kernel::crossing(&sewn), Ok(Some(_))) && matches!(kernel::crossing(&mb.body), Ok(None)) {
        return Err(runs_into());
    }
    Ok(Traced::step(sewn, &parts.iter().collect::<Vec<_>>()))
}

/// Each edge of `body` that bounds a face, whether it bounds that one only, and its middle.
fn middles(body: &kernel::Body) -> Vec<(usize, bool, Vec3)> {
    let query = Query::of(body);
    let middle = |e: usize| {
        let [t0, t1] = query.edge_interval(e)?;
        Some((e, query.edge_faces(e).len() == 1, query.edge_at(e, 0.5 * (t0 + t1))?.0))
    };
    (0..body.edge_count()).filter_map(middle).collect()
}
