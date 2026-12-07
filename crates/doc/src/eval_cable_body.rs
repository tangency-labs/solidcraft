//! A Cable feature's body ([`FeatureKind::CableBody`]): its saved route's outside diameter swept
//! along the cable where the parts are placed now. A route that holds its cable's lengths lays
//! the cable as the least-bending curve of those lengths through its anchors
//! ([`solidcraft_feature_route::shape`]), swept along a spline through that curve; a route
//! without lays it along its anchors, its rounded corners as arcs.
//!
//! Every shape is solved afresh from the anchors where they are, without the pose before: the
//! body is the same wherever the design was moved from. A motion study that follows a loop from
//! pose to pose (`route.check`) can find it on the other side of a pose where both sides bend
//! the cable alike.

use super::*;
use crate::routes::{CableRoute, RouteAnchor};
use solidcraft_feature_route::shape::{Hold, ShapeAnchor, ShapeError, ShapeOptions, shape, unit_direction};

/// Segments of the solved shape between two fit points of the swept spline, at most: 160
/// segments over the route make about 20 fit points, and the spline through them is within a
/// few hundredths of a millimetre of the solved curve for any bend the cable can take.
const SEGMENTS_PER_FIT: usize = 8;

/// Steps each rounded corner's arc is drawn in, on a route without lengths.
const ARC_STEPS: usize = 16;

fn invalid(why: impl Into<String>) -> DocError {
    DocError::Invalid(why.into())
}

/// The body of Cable feature `f` along route `route`.
pub(super) fn tool(doc: &Document, f: &Feature, route: u64) -> Result<Traced> {
    if f.component != 0 {
        return Err(invalid("a cable's body is made in the top assembly, where its route's anchors are placed"));
    }
    let route = doc.cable_routes.iter().find(|r| r.id == route).ok_or_else(|| invalid("the cable route this body follows was deleted"))?;
    let radius = route
        .od
        .filter(|d| d.is_finite() && *d > 0.0)
        .map(|d| d / 2.0)
        .ok_or_else(|| invalid(format!("cable route `{}` needs the cable's outside diameter for its body", route.name)))?;
    let placed = route.anchors.iter().enumerate().map(|(i, a)| placed_anchor(doc, route, i, a)).collect::<Result<Vec<_>>>()?;
    let path = match &route.lengths {
        Some(lengths) => solved(route, &placed, lengths)?,
        None => laid(route, &placed)?,
    };
    let points = path.points();
    let (Some(&a), Some(&b)) = (points.first(), points.get(1)) else {
        return Err(invalid("the cable has no length"));
    };
    let t = unit_direction(b - a).ok_or_else(|| invalid("the cable's first anchors are at one point"))?;
    let plane = Plane::from_normal(a, t).ok_or_else(|| invalid("the cable's section plane"))?;
    let region = Region2 { outer: Loop2::circle(Vec2::ZERO, radius), holes: Vec::new() };
    let body = kernel::sweep_point_path_with(&plane, &region, &path, &kernel::SweepControl::default())?;
    Ok(crate::lineage::pipe_tool(body, region.outer.segs.len()))
}

/// Anchor `i` of `route` in the world, where its part is placed in the design: its point and,
/// when it has one, its direction.
fn placed_anchor(doc: &Document, route: &CableRoute, i: usize, a: &RouteAnchor) -> Result<(Vec3, Option<Vec3>)> {
    let broken = || invalid(format!("anchor {} of cable route `{}` is not on its part any more; attach it again", i + 1, route.name));
    let m = anchor_frame(doc, a).ok_or_else(broken)?;
    let point = crate::apply_point(&m, a.point);
    let direction = match a.direction {
        Some(d) => Some(unit_direction(crate::apply_point(&m, d) - crate::apply_point(&m, Vec3::ZERO)).ok_or_else(broken)?),
        None => None,
    };
    Ok((point, direction))
}

/// The world frame of the part anchor `a` sits on: its occurrence path walked from the root,
/// where the design places each occurrence. `None` when the path no longer leads to the
/// component the anchor was made on.
fn anchor_frame(doc: &Document, a: &RouteAnchor) -> Option<Mat> {
    if a.occurrence.len() > crate::MAX_PLACEMENT_DEPTH + 1 {
        return None;
    }
    let (mut m, mut c) = (crate::IDENTITY, 0);
    for id in &a.occurrence {
        let o = doc.occurrences.iter().find(|o| o.id == *id && o.parent == c)?;
        m = crate::mat_mul(&m, &o.transform);
        c = o.component;
    }
    (c == a.component).then_some(m)
}

/// The least-bending cable of `lengths` through the placed anchors, as a spline through its
/// solved centreline: each anchor and evenly spaced points of each span between.
fn solved(route: &CableRoute, placed: &[(Vec3, Option<Vec3>)], lengths: &[f64]) -> Result<kernel::PointPath> {
    let anchors: Vec<ShapeAnchor> = route
        .anchors
        .iter()
        .zip(placed)
        .map(|(a, &(point, direction))| ShapeAnchor { point, hold: if a.slides { Hold::Sliding } else { Hold::Tied }, direction })
        .collect();
    let solved = shape(&anchors, lengths, None, ShapeOptions::default()).map_err(|e| match e {
        ShapeError::Invalid(why) => invalid(format!("cable route `{}`: {why}", route.name)),
        ShapeError::TooShort { first, last, deficit_mm } => invalid(format!(
            "the cable of route `{}` is {deficit_mm:.1} mm too short to reach from anchor {} to anchor {} where the parts are now",
            route.name,
            first + 1,
            last + 2
        )),
        ShapeError::Straightened { span, anchor } => invalid(format!(
            "the cable of route `{}` is pulled straight from anchor {} to anchor {} where the parts are now, so it cannot leave anchor {} along its direction",
            route.name,
            span + 1,
            span + 2,
            anchor + 1
        )),
        ShapeError::Unsettled { .. } => invalid(format!("the shape of the cable of route `{}` did not settle where the parts are now", route.name)),
    })?;
    let mut fit: Vec<Vec3> = Vec::new();
    for span in &solved.spans {
        let n = span.points.len().saturating_sub(1);
        let pieces = n.div_ceil(SEGMENTS_PER_FIT).max(2);
        // The span's first point is the last span's end, already in.
        let first = if fit.is_empty() { 0 } else { 1 };
        for k in first..=pieces {
            if let Some(&p) = span.points.get(k * n / pieces) {
                fit.push(p);
            }
        }
    }
    if fit.len() < 3 {
        return Err(invalid("the cable has no length"));
    }
    Ok(kernel::PointPath { pieces: vec![kernel::PathPiece::Spline { fit, reversed: false }] })
}

/// The cable along its placed anchors, each corner it may round as its arc.
fn laid(route: &CableRoute, placed: &[(Vec3, Option<Vec3>)]) -> Result<kernel::PointPath> {
    let pose: Vec<Vec3> = placed.iter().map(|&(p, _)| p).collect();
    let corners: Vec<(usize, f64)> = route.anchors.iter().enumerate().filter_map(|(i, a)| a.round.then_some((i, a.radius?))).collect();
    let line = if corners.is_empty() { None } else { solidcraft_feature_route::centreline(&pose, &corners, ARC_STEPS) };
    let line = match line {
        Some(line) => line,
        // Arcs that do not fit where the parts are now: the anchors' own corners.
        None => pose,
    };
    if line.len() < 2 {
        return Err(invalid(format!("cable route `{}` needs two anchors", route.name)));
    }
    Ok(kernel::PointPath::polyline(line))
}
