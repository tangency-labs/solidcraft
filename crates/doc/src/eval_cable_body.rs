//! A Cable feature's body ([`FeatureKind::CableBody`]): its saved route's outside diameter swept
//! along the cable where the parts are placed now. A route that holds its cable's lengths lays
//! the cable as the least-bending curve of those lengths through its anchors
//! ([`solidcraft_feature_route::shape`]), swept along tangent circular arcs fitted to it; a route
//! without lays it along its anchors, straight between them and round at the corners it rounds
//! ([`solidcraft_feature_route::laid_arcs`]); a Cable feature with a corner radius also rounds
//! the corners the route leaves sharp, for its body only
//! ([`solidcraft_feature_route::body_corners`]).
//!
//! Every shape is solved afresh from the anchors where they are, without the pose before: the
//! body is the same wherever the design was moved from. A motion study that follows a loop from
//! pose to pose (`route.check`) can find it on the other side of a pose where both sides bend
//! the cable alike.

use super::*;
use crate::routes::{AcceptedInstallation, CableRoute, RouteAnchor, RouteSection};
use cad_geom::lean_geom::GuideProfile;
use cad_geom::ribbon::{Lay, Station};
use solidcraft_feature_route::shape::{Hold, SWEEP_ARC_TURN, Shape, ShapeAnchor, ShapeError, ShapeOptions, WallError, shape, shape_along_guide};
use solidcraft_feature_route::{LaidError, RibbonLaidError, RoundedOutcome, Unrounded, body_corners, laid_arcs};

fn invalid(why: impl Into<String>) -> DocError {
    DocError::Invalid(why.into())
}

/// The body of Cable feature `f` along route `route`, rounding the corners a route without
/// lengths leaves sharp at `corner_radius` where the feature gives one; `warning` names the
/// corners rounded smaller to fit.
pub(super) fn tool(doc: &Document, f: &Feature, route: u64, corner_radius: Option<f64>, warning: &mut Option<String>) -> Result<Traced> {
    if f.component != 0 {
        return Err(invalid("a cable's body is made in the top assembly, where its route's anchors are placed"));
    }
    let route = doc.cable_routes.iter().find(|r| r.id == route).ok_or_else(|| invalid("the cable route this body follows was deleted"))?;
    if let Some(RouteSection::Ribbon { width, thickness }) = route.section {
        return ribbon_tool(doc, route, width, thickness, corner_radius, warning);
    }
    let radius = route
        .od
        .filter(|d| d.is_finite() && *d > 0.0)
        .map(|d| d / 2.0)
        .ok_or_else(|| invalid(format!("cable route `{}` needs the cable's outside diameter for its body", route.name)))?;
    let placed = route.anchors.iter().enumerate().map(|(i, a)| placed_anchor(doc, route, i, a)).collect::<Result<Vec<_>>>()?;
    // Where the user accepted an installation, the body follows it: a fold with two mirror
    // shapes lays the side the user installed, wherever the design was moved from.
    let accepted = route.accepted.as_ref().and_then(AcceptedInstallation::seed);
    let segs: Vec<kernel::PathSeg> = match &route.lengths {
        Some(lengths) => solved(doc, route, &placed, lengths, accepted.as_ref())?,
        None => laid(route, &placed, corner_radius, warning)?,
    };
    let body = swept_cable_body(radius, &segs)?;
    Ok(crate::lineage::pipe_tool(body, Loop2::circle(Vec2::ZERO, radius).segs.len()))
}

/// The cable's body: a round section of `radius` swept along `segs`, starting square to the path
/// at its first point. The Cable feature's body and a route check's overlap analysis share this,
/// so both sweep the same cable the same way.
pub fn swept_cable_body(radius: f64, segs: &[kernel::PathSeg]) -> Result<kernel::Body> {
    let first = segs.first().ok_or_else(|| invalid("the cable has no length"))?;
    let (t, _) = first.tangents().ok_or_else(|| invalid("the cable's first anchors are at one point"))?;
    let plane = Plane::from_normal(first.start(), t).ok_or_else(|| invalid("the cable's section plane"))?;
    let region = Region2 { outer: Loop2::circle(Vec2::ZERO, radius), holes: Vec::new() };
    Ok(kernel::sweep(&plane, &region, segs)?)
}

/// The most a flat cable's face turns between two neighbouring sections of its body where it
/// twists: 10°, so a straight between them is within 0.4 % of the ribbon's width of the twisted
/// surface (1 − cos 5°).
const RIBBON_SECTION_TURN: f64 = std::f64::consts::PI / 18.0;

/// The most sections a twisting ribbon's body is lofted through (the kernel's loft along a
/// centreline takes 50).
const RIBBON_SECTIONS: usize = 50;

/// The body of a flat cable along `route`: its rectangle swept along the route as laid along its
/// anchors, its face turned as [`solidcraft_feature_route::laid_ribbon`] lays it. With
/// `corner_radius` it also rounds the corners the route leaves sharp, as a round cable's body
/// does ([`laid`]); the ribbon lies flat around each of those unless an anchor there holds its face.
fn ribbon_tool(
    doc: &Document,
    route: &CableRoute,
    width: f64,
    thickness: f64,
    corner_radius: Option<f64>,
    warning: &mut Option<String>,
) -> Result<Traced> {
    let name = &route.name;
    if !(width.is_finite() && thickness.is_finite() && width > 0.0 && thickness > 0.0) {
        return Err(invalid(format!("cable route `{name}`'s ribbon needs a width and a thickness above 0")));
    }
    if route.lengths.is_some() {
        return Err(invalid(format!(
            "cable route `{name}` is a flat cable of set lengths, whose shape is not solved yet: clear its lengths to lay it along its anchors"
        )));
    }
    let placed = route.anchors.iter().enumerate().map(|(i, a)| placed_anchor(doc, route, i, a)).collect::<Result<Vec<_>>>()?;
    let normals = route.anchors.iter().map(|a| placed_normal(doc, a)).collect::<Vec<_>>();
    let (path, lay) = laid_ribbon(route, &placed, &normals, corner_radius, warning)?;
    let body = swept_ribbon_body(&path, &lay, width, thickness).map_err(|e| invalid(format!("the flat cable of route `{name}`: {e}")))?;
    Ok(crate::lineage::pipe_tool(body, 4))
}

/// A flat cable along `route` through its placed anchors, its face held by `normals` (world),
/// its corners as [`corners`] rounds them. The errors name the route and the anchor.
fn laid_ribbon(
    route: &CableRoute,
    placed: &[(Vec3, Option<Vec3>)],
    normals: &[Option<Vec3>],
    corner_radius: Option<f64>,
    warning: &mut Option<String>,
) -> Result<(Vec<kernel::PathSeg>, Lay)> {
    let pose: Vec<Vec3> = placed.iter().map(|&(p, _)| p).collect();
    let corners = corners(route, &pose, corner_radius, warning)?;
    let name = &route.name;
    match solidcraft_feature_route::laid_ribbon(&pose, &corners, normals) {
        Ok(laid) => Ok((laid.path, laid.lay)),
        Err(RibbonLaidError::Laid(e)) => Err(laid_error(name, e)),
        Err(RibbonLaidError::Unheld) => Err(invalid(format!(
            "the flat cable of route `{name}` has nothing holding its face: give an anchor its `normal`, or round a corner it lies flat around"
        ))),
        Err(RibbonLaidError::AlongPath { anchor }) => Err(invalid(format!(
            "anchor {} of cable route `{name}` has a `normal` along the route there: a ribbon's face looks across it",
            anchor + 1
        ))),
        Err(RibbonLaidError::Conflicting { anchor }) => Err(invalid(format!(
            "anchor {} of cable route `{name}` sits where the anchor before it does, and its `normal` holds the ribbon's face another way",
            anchor + 1
        ))),
    }
}

/// A flat cable's body: a `width` × `thickness` rectangle square to `path`, its face as `lay`
/// turns it. Where it does not twist, one sweep (the kernel's sweep carries its section by the
/// path's rotation-minimising frame, as the lay does); where it twists, a loft along the path
/// through sections at most [`RIBBON_SECTION_TURN`] apart.
pub fn swept_ribbon_body(path: &[kernel::PathSeg], lay: &Lay, width: f64, thickness: f64) -> Result<kernel::Body> {
    let (w, t) = (width / 2.0, thickness / 2.0);
    let rectangle = Loop2::polygon(&[Vec2::new(-w, -t), Vec2::new(w, -t), Vec2::new(w, t), Vec2::new(-w, t)]);
    // The section's plane: its x across the ribbon's width, its y through its thickness, so its
    // normal is the direction of travel.
    let plane = |s: &Station| Plane { origin: s.point, x: s.width, y: s.normal };
    if !lay.twisted() {
        let first = lay.station(0, 0.0).ok_or_else(|| invalid("the cable has no length"))?;
        return Ok(kernel::sweep(&plane(&first), &Region2 { outer: rectangle, holes: Vec::new() }, path)?);
    }
    // Sections evenly spaced along the whole ribbon, as closely as the loft takes them: the loft
    // interpolates them as one smooth law, and a held stretch spanned by few sections would bend
    // towards the twist beside it.
    let length = lay.length();
    let mut spacing = length / (RIBBON_SECTIONS - 10) as f64;
    let stations = loop {
        let stations = lay.stations(RIBBON_SECTION_TURN, spacing).ok_or_else(|| invalid("the ribbon's sections"))?;
        if stations.len() <= RIBBON_SECTIONS || spacing >= length {
            break stations;
        }
        spacing *= 1.25;
    };
    if stations.len() > RIBBON_SECTIONS {
        return Err(invalid(format!(
            "it twists through more than {RIBBON_SECTIONS} sections ({}): hold its face at fewer anchors, or with less twist between them",
            stations.len()
        )));
    }
    let sections: Vec<(Plane, Loop2)> = stations.iter().map(|s| (plane(s), rectangle.clone())).collect();
    Ok(kernel::loft_along_centerline(&sections, path, false)?)
}

/// A flat cable's face normal at anchor `a` in the world, where its part is placed (of any
/// length), or `None`: the anchor holds none, or its part is not placed (the anchor's point says
/// so first).
fn placed_normal(doc: &Document, a: &RouteAnchor) -> Option<Vec3> {
    let n = a.normal?;
    let m = anchor_frame(doc, &a.occurrence, a.component)?;
    Some(crate::apply_point(&m, n) - crate::apply_point(&m, Vec3::ZERO))
}

/// Anchor `i` of `route` in the world, where its part is placed in the design: its point and,
/// when it has one, its direction (of any length: the shape takes its unit).
fn placed_anchor(doc: &Document, route: &CableRoute, i: usize, a: &RouteAnchor) -> Result<(Vec3, Option<Vec3>)> {
    let broken = |why: &str| invalid(format!("anchor {} of cable route `{}` {why}", i + 1, route.name));
    let m = anchor_frame(doc, &a.occurrence, a.component).ok_or_else(|| broken("is not on its part any more; attach it again"))?;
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
fn anchor_frame(doc: &Document, occurrence: &[u64], made_on: u64) -> Option<Mat> {
    let m = doc.placement_frame(occurrence).ok()?;
    let placed = match occurrence.last() {
        Some(id) => doc.occurrences.iter().find(|o| o.id == *id)?.component,
        None => 0,
    };
    (placed == made_on).then_some(m)
}

/// The least-bending cable of `lengths` through the placed anchors, as tangent arcs through its
/// solved centreline: each anchor and evenly spaced points of each span between.
fn solved(
    doc: &Document,
    route: &CableRoute,
    placed: &[(Vec3, Option<Vec3>)],
    lengths: &[f64],
    seed: Option<&Shape>,
) -> Result<Vec<kernel::PathSeg>> {
    solved_shape(doc, route, placed, lengths, seed)?
        .arcs(SWEEP_ARC_TURN)
        .ok_or_else(|| invalid(format!("the shape of the cable of route `{}` turns too sharply to sweep where the parts are now", route.name)))
}

/// The route's cable solved where `placed` puts its anchors: what the Cable feature sweeps,
/// what `route.accept` saves, and what a route check walks pose by pose. Seeded with the
/// installation the user accepted where the route holds one, so the solve follows the cable
/// the user installed; the errors name the route and its anchors.
pub fn solved_shape(doc: &Document, route: &CableRoute, placed: &[(Vec3, Option<Vec3>)], lengths: &[f64], seed: Option<&Shape>) -> Result<Shape> {
    let anchors: Vec<ShapeAnchor> = route
        .anchors
        .iter()
        .zip(placed)
        .map(|(a, &(point, direction))| ShapeAnchor { point, hold: if a.slides { Hold::Sliding } else { Hold::Tied }, direction })
        .collect();
    let free = |e: ShapeError| match e {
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
    };
    // The route's own rounded support, when it carries one: the solve leans the cable on it
    // where that keeps it out of the material, and leaves it free where the parts have moved
    // so far that the corner no longer binds (a support pushes, never pulls).
    if let Some(profile) = support_placed(doc, route)? {
        return match shape_along_guide(&anchors, lengths, seed, profile, ShapeOptions::default()) {
            Ok(leaned) => Ok(leaned.shape),
            Err(WallError::Free(e)) => Err(free(e)),
            Err(WallError::GuideTooShort { deficit_mm, .. }) => Err(invalid(format!(
                "the cable of route `{}` is {deficit_mm:.1} mm too short to wrap its rounded guide where the parts are now",
                route.name
            ))),
            Err(WallError::Unsupported(why)) => Err(invalid(format!("cable route `{}` against its rounded guide: {why}", route.name))),
            Err(WallError::Unsettled { .. }) => {
                Err(invalid(format!("the shape of the cable of route `{}` did not settle against its rounded guide", route.name)))
            }
        };
    }
    shape(&anchors, lengths, seed, ShapeOptions::default()).map_err(free)
}

/// The route's rounded support in the world, where its part is placed: the guide profile the
/// solve leans the cable on, the cable's radius off its surface. `None` when the route
/// carries no support.
fn support_placed(doc: &Document, route: &CableRoute) -> Result<Option<GuideProfile>> {
    let Some(support) = &route.support else { return Ok(None) };
    let name = &route.name;
    let broken = |why: &str| invalid(format!("the rounded guide of cable route `{name}` {why}"));
    let m = anchor_frame(doc, &support.occurrence, support.component).ok_or_else(|| broken("is not on its part any more; attach it again"))?;
    // As the anchors read: a linked source re-read under the support may have moved the
    // corner it was attached to.
    let sources = doc.route_sources(&support.occurrence);
    if sources.iter().any(|source| !source.is_known()) || sources != support.sources {
        return Err(broken("is on a linked source that changed or could not be verified: update the link or attach it again"));
    }
    let radius = route
        .od
        .filter(|d| d.is_finite() && *d > 0.0)
        .map(|d| d / 2.0)
        .ok_or_else(|| broken("needs the cable's outside diameter to hold the centreline a cable radius off the surface"))?;
    let point = crate::apply_point(&m, support.point);
    let along = crate::apply_point(&m, support.along) - crate::apply_point(&m, Vec3::ZERO);
    let normal = crate::apply_point(&m, support.normal) - crate::apply_point(&m, Vec3::ZERO);
    GuideProfile::over_edge(point, along, normal, support.radius, radius)
        .map(Some)
        .ok_or_else(|| broken("needs an `along` perpendicular to its `normal`"))
}

/// The route's installation where the parts are placed now, for `route.accept` to save: the
/// solved shape, and the anchors' world points and directions it was solved at. Needs the
/// route's own lengths; solves cold (the acceptance is the first shape, not a follower).
pub fn installation_now(doc: &Document, route: &CableRoute) -> Result<(Shape, Vec<(Vec3, Option<Vec3>)>)> {
    let lengths = route.lengths.as_deref().ok_or_else(|| {
        invalid(format!("cable route `{}` holds no lengths: there is no cable shape to accept — give it `lengths` or `cut_length`", route.name))
    })?;
    let placed = route.anchors.iter().enumerate().map(|(i, a)| placed_anchor(doc, route, i, a)).collect::<Result<Vec<_>>>()?;
    let solved = solved_shape(doc, route, &placed, lengths, None)?;
    Ok((solved, placed))
}

/// The cable along its placed anchors: straight between them, round at each corner it rounds,
/// and with `corner_radius` round at each other corner it turns at, as large as fits up to that
/// radius (`warning` names those rounded smaller). A corner it turns without rounding, or rounds
/// more widely than its spans hold, is the feature's error, naming the anchor: a tube swept
/// through either would not keep the route.
fn laid(
    route: &CableRoute,
    placed: &[(Vec3, Option<Vec3>)],
    corner_radius: Option<f64>,
    warning: &mut Option<String>,
) -> Result<Vec<kernel::PathSeg>> {
    let pose: Vec<Vec3> = placed.iter().map(|&(p, _)| p).collect();
    let corners = corners(route, &pose, corner_radius, warning)?;
    laid_arcs(&pose, &corners).map_err(|e| laid_error(&route.name, e))
}

/// The corners a cable's body rounds along `pose`, each its anchor and radius: the route's own
/// rounded corners, and with `corner_radius` every other corner it turns at, as large as fits up
/// to that radius (`warning` names those rounded smaller; [`body_corners`]).
fn corners(route: &CableRoute, pose: &[Vec3], corner_radius: Option<f64>, warning: &mut Option<String>) -> Result<Vec<(usize, f64)>> {
    let mut corners: Vec<(usize, f64)> = route.anchors.iter().enumerate().filter_map(|(i, a)| a.round.then_some((i, a.radius?))).collect();
    let name = &route.name;
    if let Some(radius) = corner_radius {
        let (all, smaller) = body_corners(pose, &corners, radius)
            .ok_or_else(|| invalid(format!("the Cable feature of route `{name}` needs a corner radius above 0 mm")))?;
        corners = all;
        if !smaller.is_empty() {
            let at: Vec<String> = smaller.iter().map(|&(i, r)| format!("anchor {} at {r:.2} mm", i + 1)).collect();
            *warning = Some(format!(
                "cable route `{name}`: the corner radius of {radius} mm does not fit every corner where the parts are now, so the body rounds smaller there: {}",
                at.join(", ")
            ));
        }
    }
    Ok(corners)
}

/// Why route `name` cannot be laid along its anchors, naming the anchor.
fn laid_error(name: &str, e: LaidError) -> DocError {
    match e {
        LaidError::Invalid => invalid(format!("cable route `{name}` needs two anchors apart, and its rounded corners between them")),
        LaidError::Sharp { corner } => invalid(format!(
            "cable route `{name}` turns at anchor {} without rounding it, which a swept cable cannot follow: round that corner, give the Cable feature a `corner_radius`, or give the route its cable's lengths",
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
    }
}
