//! A Cable feature's body ([`FeatureKind::CableBody`]): its saved route's outside diameter swept
//! along the cable where the parts are placed now. A route that holds its cable's lengths lays
//! the cable as the least-bending curve of those lengths through its anchors
//! ([`solidcraft_feature_route::shape`]), swept along tangent circular arcs fitted to it; a route
//! without lays it along its anchors, straight between them and round at the corners it rounds
//! ([`solidcraft_feature_route::laid_arcs`]).
//!
//! Every shape is solved afresh from the anchors where they are, without the pose before: the
//! body is the same wherever the design was moved from. A motion study that follows a loop from
//! pose to pose (`route.check`) can find it on the other side of a pose where both sides bend
//! the cable alike.

use super::*;
use crate::routes::{CableRoute, RouteAnchor};
use solidcraft_feature_route::shape::{ArcPiece, Hold, ShapeAnchor, ShapeError, ShapeOptions, shape};
use solidcraft_feature_route::{LaidError, RoundedOutcome, Unrounded, laid_arcs};

/// How far the cable turns between two points the swept arcs pass through, radians. Exact arcs
/// sweep to tori, which hold for any bend wider than the cable's radius; a spline's swept control
/// net folds back on the inside of a bend several times wider.
const TURN_PER_ARC_PAIR: f64 = 0.2;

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
    let region = Region2 { outer: Loop2::circle(Vec2::ZERO, radius), holes: Vec::new() };
    let pieces = match &route.lengths {
        Some(lengths) => solved(route, &placed, lengths)?,
        None => laid(route, &placed)?,
    };
    let segs: Vec<kernel::PathSeg> = pieces
        .into_iter()
        .map(|piece| match piece {
            ArcPiece::Line { a, b } => kernel::PathSeg::Line { a, b },
            ArcPiece::Arc { a, center, axis, angle } => kernel::PathSeg::Arc { a, center, axis, angle },
        })
        .collect();
    let first = segs.first().ok_or_else(|| invalid("the cable has no length"))?;
    let (t, _) = first.tangents().ok_or_else(|| invalid("the cable's first anchors are at one point"))?;
    let plane = Plane::from_normal(first.start(), t).ok_or_else(|| invalid("the cable's section plane"))?;
    let body = kernel::sweep(&plane, &region, &segs)?;
    Ok(crate::lineage::pipe_tool(body, region.outer.segs.len()))
}

/// Anchor `i` of `route` in the world, where its part is placed in the design: its point and,
/// when it has one, its direction (of any length: the shape takes its unit).
fn placed_anchor(doc: &Document, route: &CableRoute, i: usize, a: &RouteAnchor) -> Result<(Vec3, Option<Vec3>)> {
    let broken = |why: &str| invalid(format!("anchor {} of cable route `{}` {why}", i + 1, route.name));
    let m = anchor_frame(doc, a).ok_or_else(|| broken("is not on its part any more; attach it again"))?;
    // As the route reader has it: a linked source re-read under the anchor may have moved the
    // point it was attached to.
    let sources = doc.route_sources(&a.occurrence);
    if sources.iter().any(|source| !source.is_known()) || sources != a.sources {
        return Err(broken("is on a linked source that changed or could not be verified: update the link or attach it again"));
    }
    let point = crate::apply_point(&m, a.point);
    let direction = a.direction.map(|d| crate::apply_point(&m, d) - crate::apply_point(&m, Vec3::ZERO));
    Ok((point, direction))
}

/// The world frame of the part anchor `a` sits on: its occurrence path walked from the root,
/// where the design places each occurrence (an inactive pattern copy places nothing). `None`
/// when the path no longer leads to the component the anchor was made on.
fn anchor_frame(doc: &Document, a: &RouteAnchor) -> Option<Mat> {
    let m = doc.placement_frame(&a.occurrence).ok()?;
    let component = match a.occurrence.last() {
        Some(id) => doc.occurrences.iter().find(|o| o.id == *id)?.component,
        None => 0,
    };
    (component == a.component).then_some(m)
}

/// The least-bending cable of `lengths` through the placed anchors, as tangent arcs through its
/// solved centreline: each anchor and evenly spaced points of each span between.
fn solved(route: &CableRoute, placed: &[(Vec3, Option<Vec3>)], lengths: &[f64]) -> Result<Vec<ArcPiece>> {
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
    solved
        .arcs(TURN_PER_ARC_PAIR)
        .ok_or_else(|| invalid(format!("the shape of the cable of route `{}` turns too sharply to sweep where the parts are now", route.name)))
}

/// The cable along its placed anchors: straight between them, round at each corner it rounds.
/// A corner it turns without rounding, or rounds more widely than its spans hold, is the
/// feature's error, naming the anchor: a tube swept through either would not keep the route.
fn laid(route: &CableRoute, placed: &[(Vec3, Option<Vec3>)]) -> Result<Vec<ArcPiece>> {
    let pose: Vec<Vec3> = placed.iter().map(|&(p, _)| p).collect();
    let corners: Vec<(usize, f64)> = route.anchors.iter().enumerate().filter_map(|(i, a)| a.round.then_some((i, a.radius?))).collect();
    let name = &route.name;
    laid_arcs(&pose, &corners).map_err(|e| match e {
        LaidError::Invalid => invalid(format!("cable route `{name}` needs two anchors apart, and its rounded corners between them")),
        LaidError::Sharp { corner } => invalid(format!(
            "cable route `{name}` turns at anchor {} without rounding it, which a swept cable cannot follow: round that corner, or give the route its cable's lengths",
            corner + 1
        )),
        LaidError::Rounding(outcome) => invalid(match outcome {
            RoundedOutcome::Short { span, deficit_mm } => format!(
                "the rounded corners of cable route `{name}` do not fit between anchors {} and {} where the parts are now: {deficit_mm:.2} mm short; reduce their radii",
                span + 1,
                span + 2
            ),
            RoundedOutcome::UnresolvedSpan { span, .. } => format!(
                "the rounded corners of cable route `{name}` only just meet between anchors {} and {} where the parts are now; reduce their radii",
                span + 1,
                span + 2
            ),
            RoundedOutcome::Unrounded { corner, reason: Unrounded::FoldBack } => {
                format!("cable route `{name}` folds straight back at anchor {} where the parts are now, which no arc rounds", corner + 1)
            }
            RoundedOutcome::Unrounded { corner, .. } | RoundedOutcome::UnresolvedCorner { corner, .. } => {
                format!("the corner of cable route `{name}` at anchor {} cannot be rounded where the parts are now", corner + 1)
            }
            RoundedOutcome::Fits(_) => format!("cable route `{name}`'s rounded corners"),
        }),
    })
}
