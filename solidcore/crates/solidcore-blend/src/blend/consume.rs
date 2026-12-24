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
use crate::query::api_queries::edge_closest_point;
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::query::face::p1::point_inside_face;
use crate::topology::edgeuse::{p1 as eu, p2 as eu2};
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, vertex, EdgeId, FaceId};
use crate::{Brep, Kernel, Point3, Result, Vec3};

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

/// The plan for the convex blend of size `size` (radius or distance) of `picked` of `b`: `None`
/// where an edge is concave (a blend that adds material is no heal's fill taken off) or no face
/// is swallowed. A face is taken as swallowed (a candidate the application's test of the result
/// settles) where two or more of its edges are picked, every vertex of it ends a picked edge of
/// it, each of its other edges is no longer than [`ACROSS`] sizes, and no point of it is found
/// past the reach of the blend of every one of its edges ([`reaches_past_bands`]): a strip
/// between two picked edges, or a small cut whose sides are picked, not a face the blend runs
/// round.
///
/// # Errors
/// The kernel's errors from the topology walks, the edges' curves and the bounding box.
pub fn plan(k: &Kernel, b: &mut Brep, picked: &[EdgeId], size: f64) -> Result<Option<Consume>> {
    for &e in picked {
        if is_concave_edge(k, b, e)? {
            return Ok(None);
        }
    }
    let mut swallowed = BTreeSet::new();
    for &e in picked {
        for f in edge::faces(b, e, None)? {
            if swallowed.contains(&f) || !is_swallowed(k, b, f, picked, size)? {
                continue;
            }
            swallowed.insert(f);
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
    let part = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(part > 0.0 && part.is_finite()) {
        return Ok(None);
    }
    Ok(Some(Consume {
        swallowed: swallowed.into_iter().collect(),
        beyond: beyond.into_iter().collect(),
        kept,
        tolerance: (part * 1e-9).max(1e-9),
        outside: part * part * part * 1e-12,
    }))
}

/// How long, in blend sizes, an edge of a swallowed face that is not picked may be ([`plan`]):
/// the strip's ends, the cut's foot; and how far from its edges a point of such a face may lie,
/// but beside a sharper edge ([`band_reach`]).
pub const ACROSS: f64 = 4.0;

/// Whether face `f` is taken as swallowed by the blend of size `size` of `picked` ([`plan`]).
fn is_swallowed(k: &Kernel, b: &mut Brep, f: FaceId, picked: &[EdgeId], size: f64) -> Result<bool> {
    let all = face_edges(b, f)?;
    let on: Vec<EdgeId> = all.iter().copied().filter(|x| picked.contains(x)).collect();
    if on.len() < 2 {
        return Ok(false);
    }
    let mut ends = BTreeSet::new();
    for &e in &on {
        ends.extend(edge::start_vertex(b, e)?);
        ends.extend(edge::end_vertex(b, e)?);
    }
    for &e in all.iter().filter(|x| !on.contains(x)) {
        let (Some(s), Some(t)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
            return Ok(false);
        };
        if !(ends.contains(&s) && ends.contains(&t)) {
            return Ok(false);
        }
        // the chord: a candidate's filter, the result's test settles it
        let across = (vertex::point(b, t)? - vertex::point(b, s)?).length();
        if across > ACROSS * size || across.is_nan() {
            return Ok(false);
        }
    }
    Ok(!reaches_past_bands(k, b, f, &all, size)?)
}

/// How far, in blend sizes, the blend of edge `e` of face `f` reaches along the face, and never
/// under [`ACROSS`]: a ball between faces at an angle `a` inside the material touches each at
/// `1 / tan(a / 2)` radii from their edge, 11 at 10 degrees. The largest at five places along
/// the edge; `None` where the kernel can't tell the angle.
fn band_reach(k: &Kernel, b: &mut Brep, f: FaceId, e: EdgeId) -> Result<Option<f64>> {
    let Some(on) = edge::edgeuse_of_face(b, e, Some(f))? else {
        return Ok(None);
    };
    let Some(across) = eu::radial(b, on)? else {
        return Ok(None);
    };
    let interval = edge::interval(b, e)?;
    let options = eu2::StepOffOptions::default();
    let mut reach = ACROSS;
    for part in [0.1, 0.3, 0.5, 0.7, 0.9] {
        let t = interval.evaluate(part);
        let mut into = [Vec3::ZERO; 2];
        for (side, u) in into.iter_mut().zip([on, across]) {
            match eu2::evaluate_binormal_step_off(k, b, u, t, 0.0, &options) {
                Ok(at) => *side = at.binormal,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => return Ok(None),
            }
        }
        // 1 / tan(a / 2) = sin a / (1 - cos a), of the unit directions into the two faces
        let [n, m] = into;
        let here = n.cross(m).length() / (1.0 - n.dot(m));
        if !here.is_finite() {
            return Ok(None);
        }
        reach = reach.max(here);
    }
    Ok(Some(reach))
}

/// Whether a point of face `f` is found that lies farther from every one of its edges `all` than
/// a blend of size `size` of that edge reaches ([`band_reach`]): the bands along them leave that
/// point, so they do not swallow the face. Without it a face whose whole rim is picked (the foot
/// of a loft, chamfered all round) has no other edge to tell it by, and the heal spends minutes
/// extending its walls (#38005).
///
/// The points tried are the mean of the edges' middles, and the point halfway between each
/// edge's middle and the edge middle farthest from it. A point off the face says nothing, nor
/// does one the kernel cannot place: the application's test of the result still settles those.
fn reaches_past_bands(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    all: &[EdgeId],
    size: f64,
) -> Result<bool> {
    let mut middles = Vec::with_capacity(all.len());
    let mut reaches = Vec::with_capacity(all.len());
    for &e in all {
        let Some(reach) = band_reach(k, b, f, e)? else {
            return Ok(false);
        };
        reaches.push(reach * size);
        let Some(curve) = edge::curve(b, e)? else {
            return Ok(false);
        };
        let interval = edge::interval(b, e)?;
        middles.push(curve.evaluate_point(k, interval.evaluate(0.5))?);
    }
    let Some(&first) = middles.first() else {
        return Ok(false);
    };
    let share = 1.0 / middles.len() as f64;
    let mean = middles
        .iter()
        .fold(first, |at, &m| at + (m - first) * share);
    let halfway = middles.iter().filter_map(|&m| {
        let far = middles
            .iter()
            .max_by(|p, q| m.distance(**p).total_cmp(&m.distance(**q)))?;
        Some(m + (*far - m) * 0.5)
    });
    let tolerance = ACROSS * size * 1e-6;
    for p in std::iter::once(mean).chain(halfway) {
        // the cheap test first: most points of a narrow face are near one of its edges' middles
        let mut near_middle = middles.iter().zip(&reaches);
        if near_middle.any(|(m, &reach)| m.distance(p) <= reach) {
            continue;
        }
        let mut clear = true;
        for (&e, &reach) in all.iter().zip(&reaches) {
            match edge_closest_point(k, b, e, p) {
                Ok(near) if near.closest.distance > reach => {}
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Ok(_) | Err(_) => {
                    clear = false;
                    break;
                }
            }
        }
        if !clear {
            continue;
        }
        match point_inside_face(k, b, f, p, tolerance) {
            Ok(true) => return Ok(true),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Ok(false) | Err(_) => {}
        }
    }
    Ok(false)
}
