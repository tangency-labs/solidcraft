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
//!
//! The concave case is narrower (tangency-labs/solidcraft#22150): a flat strip whose two long
//! edges are both picked, parallel and concave, such as the floor of a V groove. A ball too
//! large to touch the strip touches both sides instead, on the part with the strip taken out,
//! where the sides meet behind it. [`plan`] decides that from the planes (`groove`). The
//! result holds the whole of the part as it was, the other way round from the convex case.

use std::collections::BTreeSet;

use crate::blend::carried_face::{plane_normal, SQUARE};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::blend::run_out::holds_contact_line;
use crate::blend::straight_wedge::{straight_wedge, StraightWedge, CORNER};
use crate::math::det;
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, vertex, EdgeId, FaceId};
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
    /// trillionth of the cube of the part's size. Where the edges are concave, the volume of
    /// the part as it was outside the blend below which the blend holds it.
    pub outside: f64,
    /// Whether the edges are concave: the two sides of a strip, rounded over it ([`plan`]).
    pub concave: bool,
}

/// The plan for the blend of size `size` (radius or distance) of `picked` of `b`: `None` where
/// no face is swallowed, where convex and concave edges are mixed, or where the edges are
/// concave and are not the two sides of one strip that a round of radius `size` uses up (the
/// module's concave case, for rounds only). A face is taken as swallowed (a candidate the application's test of the result
/// settles) where two or more of its edges are picked, every vertex of it ends a picked edge of
/// it, and each of its other edges is no longer than [`ACROSS`] sizes: a strip between two
/// picked edges, or a small cut whose sides are picked, not a face the blend runs round.
///
/// # Errors
/// The kernel's errors from the topology walks, the edges' curves and the bounding box.
pub fn plan(k: &Kernel, b: &mut Brep, picked: &[EdgeId], size: f64) -> Result<Option<Consume>> {
    let mut concave_edges = 0usize;
    for &e in picked {
        if is_concave_edge(k, b, e)? {
            concave_edges += 1;
        }
    }
    let concave = concave_edges > 0;
    if concave && (concave_edges != picked.len() || picked.len() != 2) {
        return Ok(None);
    }
    let mut swallowed = BTreeSet::new();
    for &e in picked {
        for f in edge::faces(b, e, None)? {
            if swallowed.contains(&f) || !is_swallowed(b, f, picked, size)? {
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
    let tolerance = (part * 1e-9).max(1e-9);
    if concave {
        let (Some(&strip), 1, &[first, second]) = (swallowed.first(), swallowed.len(), picked)
        else {
            return Ok(None);
        };
        if !groove(k, b, strip, [first, second], size, tolerance)? {
            return Ok(None);
        }
    }
    Ok(Some(Consume {
        swallowed: swallowed.into_iter().collect(),
        beyond: beyond.into_iter().collect(),
        kept,
        tolerance,
        outside: part * part * part * 1e-12,
        concave,
    }))
}

/// How long, in blend sizes, an edge of a swallowed face that is not picked may be ([`plan`]):
/// the strip's ends, the cut's foot.
pub const ACROSS: f64 = 4.0;

/// Whether face `f` is taken as swallowed by the blend of size `size` of `picked` ([`plan`]).
fn is_swallowed(b: &mut Brep, f: FaceId, picked: &[EdgeId], size: f64) -> Result<bool> {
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
    Ok(true)
}

/// Whether a round of radius `r` on the concave `edges`, both on the flat face `strip`, uses the
/// strip up as one ball touching the two other faces. All of:
///
/// - both edges are straight between flat faces ([`straight_wedge`]), parallel, end to end
///   level, and at each end every other face at their vertices is flat and square to them;
/// - the other two faces' planes meet behind the strip, where the ball's centre line is the
///   crossing of those planes each moved out by `r`;
/// - each contact line lies beyond its edge, on its face;
/// - every point of the strip is more than `r` from the centre line: it lies behind the round.
///
/// A ball that reaches the strip leaves some of it, and is the ordinary blend's to build.
fn groove(
    k: &Kernel,
    b: &mut Brep,
    strip: FaceId,
    edges: [EdgeId; 2],
    r: f64,
    tolerance: f64,
) -> Result<bool> {
    let [first, second] = edges;
    let (Some(one), Some(two)) = (
        straight_wedge(k, b, first, tolerance)?,
        straight_wedge(k, b, second, tolerance)?,
    ) else {
        return Ok(false);
    };
    // the face of each edge that is not the strip, and the direction into it
    let side = |one: &StraightWedge| match one.faces {
        [f, g] if f == strip => Some((g, one.into[1])),
        [g, f] if f == strip => Some((g, one.into[0])),
        _ => None,
    };
    let (Some((face_one, up_one)), Some((face_two, up_two))) = (side(&one), side(&two)) else {
        return Ok(false);
    };
    let along = one.along;
    let length = (one.end - one.start).length();
    if along.cross(two.along).length() > SQUARE {
        return Ok(false);
    }
    let levels = [two.start, two.end].map(|p| (p - one.start).dot(along));
    let level = |low: f64, high: f64| low.abs() <= tolerance && (high - length).abs() <= tolerance;
    if !(level(levels[0], levels[1]) || level(levels[1], levels[0])) {
        return Ok(false);
    }
    for wedge in [&one, &two] {
        if !square_ends(k, b, wedge, tolerance)? {
            return Ok(false);
        }
    }
    // the second edge from the first, square to them: across the strip
    let across = two.start - one.start;
    let across = across - along * across.dot(along);
    let width = across.length();
    // the sides' planes meet at `-up_one * deep_one`, which is also `across - up_two * deep_two`
    let cos = up_one.dot(up_two);
    let sin2 = 1.0 - cos * cos;
    if !(width > tolerance && sin2 > CORNER) {
        return Ok(false);
    }
    let (on_one, on_two) = (across.dot(up_one), across.dot(up_two));
    let deep_one = (on_two * cos - on_one) / sin2;
    let deep_two = on_two + deep_one * cos;
    if !(deep_one > tolerance && deep_two > tolerance) {
        return Ok(false);
    }
    // the ball's centre, from the first edge, and its tangent length from where the planes meet
    let sin = det::sqrt(sin2);
    let centre = (up_one + up_two) * (r / sin) - up_one * deep_one;
    let tangent = r * (1.0 + cos) / sin;
    let nearest = (centre.dot(across) / (width * width)).clamp(0.0, 1.0);
    let clear = (centre - across * nearest).length();
    if clear.is_nan() || clear <= r + tolerance {
        return Ok(false);
    }
    for (wedge, face, into, reach) in [
        (&one, face_one, up_one, tangent - deep_one),
        (&two, face_two, up_two, tangent - deep_two),
    ] {
        if reach.is_nan() || reach <= tolerance {
            return Ok(false);
        }
        let run = (wedge.end - wedge.start).length();
        // the whole line, but for its two ends on the end faces' edges: the ends are square
        // ([`square_ends`]), so nothing of the line is left to them
        let inset = (2.0 * tolerance).min(run * 0.5);
        if !holds_contact_line(
            k,
            b,
            wedge,
            face,
            into,
            [inset, run - inset],
            reach,
            tolerance,
        )? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether, at both ends of `w`'s edge, every face at the vertex other than the edge's two is
/// flat and square to the edge.
fn square_ends(k: &Kernel, b: &mut Brep, w: &StraightWedge, tolerance: f64) -> Result<bool> {
    for v in w.vertices {
        for e in vertex::edges(b, v, None)? {
            for f in edge::faces(b, e, None)? {
                if w.faces.contains(&f) {
                    continue;
                }
                let Some(normal) = plane_normal(k, b, f, tolerance)? else {
                    return Ok(false);
                };
                if normal.cross(w.along).length() > SQUARE {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}
