//! Boxes that hold a record's curves and surfaces, proved from the record alone: no kernel body
//! is built and no extremum solved, so a box is known for a part read from a file before anything
//! measures it. [`crate::Body::loose_bounds`] is the box of a body already built. Ops reads the
//! record and picks the proof each curve or surface has; the boxes are `cad_geom`'s
//! ([`cad_geom::enclosure`]).

use cad_geom::enclosure::{
    hold_ball, hold_box, hold_conic, hold_point, hold_weighted, slack, within_domain,
};
use cad_geom::Aabb3;
use solidcore_record::brep::blend::BlendDefinition;
use solidcore_record::brep::{Brep, Curve, Face, Frame, Surface};
use solidcore_record::Vec3;

use crate::affine::{transformed_box, Matrix};

/// `v` as the record's vector.
fn v3([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

/// `v`'s three numbers.
fn array(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// A box holding every point of a record's edges, each on its curve ([`parameters()`]) at
/// parameters within its interval. Empty for a record with no edge; `None` when a curve gives no
/// such box, or a number in it is not finite.
///
/// Why it holds them, in exact arithmetic (the rounding of an evaluation is the caller's margin):
/// - a line, `start + (end - start) t`: each coordinate runs between its values at the
///   interval's ends;
/// - a circle or an ellipse: [`hold_conic`];
/// - a polyline: on a segment between two of its points, or its first or last point;
/// - a spline: with the interval within its domain ([`within_domain`]) and every weight above
///   zero, each point is a convex combination of the control points. Any other gives no box;
/// - an intersection curve is solved off its leader, by any amount: no box.
///
/// [`parameters()`]: solidcore_record::brep::Edge::parameters
#[must_use]
pub fn edge_bounds(record: &Brep) -> Option<Aabb3> {
    let mut b = Aabb3::EMPTY;
    for e in &record.edges {
        hold_curve(e.parameters(), e.interval, &mut b)?;
    }
    Some(b)
}

/// A box holding every point of a record's vertices, edges and faces, and so the exact box
/// ([`crate::Body::bounds`]) of the body it builds: its vertices, its edges' box
/// ([`edge_bounds`]) and, for each face, a box holding what its surface reaches past its edges,
/// grown by [`slack`]. `None` where an edge or a face is not bounded so, or a number is not
/// finite.
#[must_use]
pub fn enclosing_bounds(record: &Brep) -> Option<Aabb3> {
    let mut b = edge_bounds(record)?;
    for v in &record.vertices {
        hold_point(&mut b, v3(v.point))?;
    }
    for f in &record.faces {
        hold_face(f, &mut b)?;
    }
    grown(record, &b)
}

/// [`enclosing_bounds`] of `record` placed by `matrix`, without moving the record: the part's
/// box, `measured` where its exact box is known and proved from the record where it is not,
/// moved by the placement and grown by [`slack`].
#[must_use]
pub fn placed_enclosing_bounds(
    record: &Brep,
    measured: Option<Aabb3>,
    matrix: &Matrix,
) -> Option<Aabb3> {
    let part = match measured {
        Some(b) => grown(record, &b)?,
        None => enclosing_bounds(record)?,
    };
    let (lo, hi) = transformed_box(matrix, array(part.min), array(part.max)).ok()?;
    let moved = Aabb3 {
        min: v3(lo),
        max: v3(hi),
    };
    grown(record, &moved)
}

/// `b` grown by [`slack`] at the record's largest tolerance; `None` for an empty box or one that
/// is not finite.
fn grown(record: &Brep, b: &Aabb3) -> Option<Aabb3> {
    if b.is_empty() {
        return None;
    }
    let tolerance = record
        .vertices
        .iter()
        .map(|v| v.tolerance)
        .chain(record.edges.iter().map(|e| e.tolerance))
        .fold(record.tolerance, f64::max);
    let b = b.inflated(slack(b, tolerance));
    (b.min.is_finite() && b.max.is_finite()).then_some(b)
}

/// How far a face's surface may lie from its stored NURBS form (`face.nurbs`), as its definition
/// says; `None` when the record does not store it (a blend with no bound, say).
#[must_use]
pub fn stored_form_bound(surface: &Surface) -> Option<f64> {
    let stored = |bound: f64| (bound.is_finite() && bound >= 0.0).then_some(bound);
    match surface {
        Surface::Blend { definition } => match definition.as_ref() {
            BlendDefinition::ExactRound(_) => Some(0.0),
            BlendDefinition::Procedural(r) => stored(r.bound),
            BlendDefinition::Offset(r) => stored(r.bound),
            _ => None,
        },
        Surface::Sweep { definition } => stored(definition.bound),
        _ => Some(0.0),
    }
}

/// The box of a spline surface's control points, every weight above zero; `None` for any other
/// surface, a spline with no point or an empty row, and a number that is not finite.
#[must_use]
pub fn control_box(surface: &Surface) -> Option<Aabb3> {
    let mut b = Aabb3::EMPTY;
    match surface {
        Surface::Spline { points, .. } => {
            for row in points {
                (!row.is_empty()).then_some(())?;
                row.iter().try_for_each(|p| hold_point(&mut b, v3(*p)))?;
            }
        }
        Surface::RationalSpline { homogeneous, .. } => {
            for row in homogeneous {
                (!row.is_empty()).then_some(())?;
                hold_weighted(&mut b, row)?;
            }
        }
        _ => return None,
    }
    (!b.is_empty()).then_some(b)
}

/// Grows `b` by a box holding the points of `face` that the box of its edges may not hold
/// ([`enclosing_bounds`]). Why it holds them, in exact arithmetic:
/// - a face on a plane lies within the hull of its edges;
/// - a face on a cylinder or a cone too: its surface is a straight line along `v` at each `u`,
///   and at each `u` the face spans pieces of that line whose ends lie on its edges (or are its
///   apex, a vertex);
/// - a face on a sphere or a ball patch lies in the sphere's box, and one on a torus in the box
///   of the sphere about its centre with the radii's sum for radius;
/// - a face on a spline, with its domain within the knots' ([`within_domain`]) and every weight
///   above zero, is a convex combination of the control points there;
/// - a face with a stored NURBS form (`face.nurbs`, including a procedural blend or sweep) lies
///   within the net's hull grown by the bound its definition stores ([`stored_form_bound`]).
///
/// A revolution, or a blend or a sweep without a NURBS form or a stored bound, or a spline that
/// fails those checks gives no box.
fn hold_face(face: &Face, b: &mut Aabb3) -> Option<()> {
    if let Some(form) = &face.nurbs {
        let bound = stored_form_bound(&face.surface)?;
        return hold_box(b, &spline_box(form, face.domain)?.inflated(bound));
    }
    match &face.surface {
        Surface::Plane { .. }
        | Surface::PlaneThrough { .. }
        | Surface::Cylinder { .. }
        | Surface::Cone { .. } => Some(()),
        Surface::Sphere { frame, radius } => hold_ball(b, v3(frame.origin), *radius),
        Surface::BallPatch { center, radius } => hold_ball(b, v3(*center), *radius),
        Surface::Torus {
            frame,
            major_radius,
            minor_radius,
            ..
        } => hold_ball(b, v3(frame.origin), major_radius.abs() + minor_radius.abs()),
        Surface::Spline { .. } | Surface::RationalSpline { .. } => {
            hold_box(b, &spline_box(&face.surface, face.domain)?)
        }
        Surface::PlacedRevolution { .. } | Surface::Blend { .. } | Surface::Sweep { .. } => None,
    }
}

/// The box of a spline surface over `domain` (`[[u0, u1], [v0, v1]]`), as [`hold_face`] says;
/// `None` for any other surface, or one that fails its checks.
fn spline_box(surface: &Surface, [[u0, u1], [v0, v1]]: [[f64; 2]; 2]) -> Option<Aabb3> {
    let (u_knots, v_knots, rows, columns, equal_rows) = match surface {
        Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => {
            let columns = points.first().map(Vec::len)?;
            let equal = points.iter().all(|row| row.len() == columns);
            (u_knots, v_knots, points.len(), columns, equal)
        }
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => {
            let columns = homogeneous.first().map(Vec::len)?;
            let equal = homogeneous.iter().all(|row| row.len() == columns);
            (u_knots, v_knots, homogeneous.len(), columns, equal)
        }
        _ => return None,
    };
    if !equal_rows || ![u0, u1, v0, v1].iter().all(|t| t.is_finite()) {
        return None;
    }
    within_domain(u_knots, rows, u0.min(u1), u0.max(u1))?;
    within_domain(v_knots, columns, v0.min(v1), v0.max(v1))?;
    control_box(surface)
}

/// Grows `b` by a box holding `c` at parameters within `interval` ([`edge_bounds`]).
fn hold_curve(c: &Curve, [t0, t1]: [f64; 2], b: &mut Aabb3) -> Option<()> {
    if !(t0.is_finite() && t1.is_finite()) {
        return None;
    }
    let (lo, hi) = (t0.min(t1), t0.max(t1));
    let axes = |frame: &Frame| [v3(frame.x_axis), v3(frame.y_axis)];
    match c {
        Curve::Line { start, end } => {
            let (s, d) = (v3(*start), v3(*end) - v3(*start));
            hold_point(b, s + d * lo)?;
            hold_point(b, s + d * hi)
        }
        Curve::Circle { frame, radius } => {
            hold_conic(b, v3(frame.origin), axes(frame), [*radius, *radius])
        }
        Curve::Ellipse { frame, radii } => hold_conic(b, v3(frame.origin), axes(frame), *radii),
        Curve::Polyline { points } => points.iter().try_for_each(|p| hold_point(b, v3(*p))),
        Curve::Spline { knots, points } => {
            within_domain(knots, points.len(), lo, hi)?;
            points.iter().try_for_each(|p| hold_point(b, v3(*p)))
        }
        Curve::RationalSpline { knots, homogeneous } => {
            within_domain(knots, homogeneous.len(), lo, hi)?;
            hold_weighted(b, homogeneous)
        }
        Curve::SurfaceIntersection { .. } => None,
    }
}

#[cfg(test)]
#[path = "record_bounds_tests.rs"]
mod tests;
