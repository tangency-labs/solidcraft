//! The plan of a convex blend whose bands swallow small faces whole: for an application that
//! builds it as the blend of the part with those faces taken out and their neighbours extended
//! to meet (solidcore-ops `blend::consume`).
//!
//! Not upstream (solidcore's). Where a round or chamfer is asked on two or more edges of one face
//! (a narrow strip between two picked edges, a small corner cut whose top and both uprights are
//! picked) and is wider than that face, the face lies wholly in what the blend takes off: the
//! ball rolls off it onto the faces beyond. [`plan`] names those faces, the faces across their
//! picked edges (whose new edges the application blends once the faces are taken out), a point on
//! each other picked edge (to find it again), and the tolerances the application tests the
//! result to: within the part as it was, up to what a boolean of coincident faces leaves.

use std::collections::BTreeSet;

use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, EdgeId, FaceId};
use crate::{Brep, Kernel, Point3, Result};

/// A swallowed-faces plan ([`plan`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Consume {
    /// The faces with two or more picked edges: taken out.
    pub swallowed: Vec<FaceId>,
    /// The faces across picked edges of those: their new edges are blended.
    pub beyond: Vec<FaceId>,
    /// A point on each picked edge not on a swallowed face, its middle: found again on the part
    /// with the faces taken out.
    pub kept: Vec<Point3>,
    /// The distance points are found within: a billionth of the part's size.
    pub tolerance: f64,
    /// The volume of the blend outside the part as it was below which it lies within it: a
    /// trillionth of the cube of the part's size.
    pub outside: f64,
}

/// The plan for the convex blend of `picked` of `b`: `None` where an edge is concave (a blend
/// that adds material is no heal's fill taken off) or no face has two picked edges.
///
/// # Errors
/// The kernel's errors from the topology walks, the edges' curves and the bounding box.
pub fn plan(k: &Kernel, b: &mut Brep, picked: &[EdgeId]) -> Result<Option<Consume>> {
    for &e in picked {
        if is_concave_edge(k, b, e)? {
            return Ok(None);
        }
    }
    let mut swallowed = BTreeSet::new();
    for &e in picked {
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
        return Ok(None);
    }
    let mut beyond = BTreeSet::new();
    let mut kept = Vec::new();
    for &e in picked {
        let faces = edge::faces(b, e, None)?;
        if faces.iter().any(|f| swallowed.contains(f)) {
            beyond.extend(faces.into_iter().filter(|f| !swallowed.contains(f)));
            continue;
        }
        let Some(curve) = edge::curve(b, e)? else {
            return Ok(None);
        };
        let interval = edge::interval(b, e)?;
        kept.push(curve.evaluate_point(k, interval.evaluate(0.5))?);
    }
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(None);
    }
    Ok(Some(Consume {
        swallowed: swallowed.into_iter().collect(),
        beyond: beyond.into_iter().collect(),
        kept,
        tolerance: (size * 1e-9).max(1e-9),
        outside: size * size * size * 1e-12,
    }))
}
