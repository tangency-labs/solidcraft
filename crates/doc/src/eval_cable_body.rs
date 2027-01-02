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
//!
//! A cable is solved in the frame of its first anchor's part ([`part_frame`]), so where its
//! anchors sit as before relative to that part, the cable is the one before, moved with it: a
//! joint drive that carries a whole leg moves the leg's cables rather than laying them again
//! ([`CABLES_KEPT`]).
//!
//! A route that carries wires or a sheath makes a body for each wire, sleeve and cuff instead of
//! the one tube ([`bundle_tools`]), along the same centreline.

use super::*;
use crate::routes::{AcceptedInstallation, CableRoute, RouteAnchor, RouteSection, RouteSheath};
use cad_geom::harness_bundle::round_section;
use cad_geom::lean_geom::GuideProfile;
use cad_geom::ribbon::{Lay, Station};
use solidcraft_feature_route::bundle::{BundleSpec, HarnessError, SheathPart, SheathSpan};
use solidcraft_feature_route::shape::{
    Hold, Rigid3, SWEEP_ARC_TURN, Shape, ShapeAnchor, ShapeError, ShapeOptions, WallError, shape, shape_along_guide,
};
use solidcraft_feature_route::wire_table::wire_color;
use solidcraft_feature_route::{LaidError, RibbonLaidError, RoundedOutcome, Unrounded, body_corners, laid_arcs, laid_stations};

fn invalid(why: impl Into<String>) -> DocError {
    DocError::Invalid(why.into())
}

/// The bodies of Cable feature `f` along route `route`, rounding the corners a route without
/// lengths leaves sharp at `corner_radius` where the feature gives one; `warning` names the
/// corners rounded smaller to fit. One body, but for a route with wires or a sheath
/// ([`bundle_tools`]).
pub(super) fn tools(doc: &Document, f: &Feature, route: u64, corner_radius: Option<f64>, warning: &mut Option<String>) -> Result<Vec<Traced>> {
    if f.component != 0 {
        return Err(invalid("a cable's body is made in the top assembly, where its route's anchors are placed"));
    }
    let route = doc.cable_routes.iter().find(|r| r.id == route).ok_or_else(|| invalid("the cable route this body follows was deleted"))?;
    if let Some(RouteSection::Ribbon { width, thickness }) = route.section {
        return Ok(vec![ribbon_tool(doc, route, width, thickness, corner_radius, warning)?]);
    }
    if route.is_bundle() {
        return bundle_tools(doc, route, corner_radius, warning);
    }
    Ok(vec![single_tube_tool(doc, route, corner_radius, warning)?])
}

/// The one tube of a route without wires and a sheath.
fn single_tube_tool(doc: &Document, route: &CableRoute, corner_radius: Option<f64>, warning: &mut Option<String>) -> Result<Traced> {
    let radius = route
        .od
        .filter(|d| d.is_finite() && *d > 0.0)
        .map(|d| d / 2.0)
        .ok_or_else(|| invalid(format!("cable route `{}` needs the cable's outside diameter for its body", route.name)))?;
    let anchors = effective_anchors(doc, route)?;
    let placed = anchors.iter().enumerate().map(|(i, a)| placed_anchor(doc, route, i, a)).collect::<Result<Vec<_>>>()?;
    let frame = first_part_frame(doc, &anchors, &placed);
    // Where the user accepted an installation, the body follows it: a fold with two mirror
    // shapes lays the side the user installed, wherever the design was moved from. That seed
    // is in the world, so such a cable is never one moved from before.
    let accepted = route.accepted.as_ref().and_then(AcceptedInstallation::seed);
    // A guide can move while every anchor stays put. The anchor-only key cannot stand in
    // for placing the guide and checking that its linked source is still the one we saved.
    let key = frame
        .filter(|_| route.accepted.is_none() && route.support.is_none())
        .map(|frame| CableKey::of(route, &anchors, radius, corner_radius, &placed, frame));
    let kept = key.as_ref().and_then(|key| CABLES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(|k| k.matches(key)));
    let body = match (kept, &key) {
        (Some((body, then, smaller)), Some(key)) => {
            // The corners rounded smaller, named for this route: another route of the same
            // numbers can have put the body.
            if let Some(said) = smaller_corners_warning(route, corner_radius, &smaller) {
                *warning = Some(said);
            }
            moved(&body, then, key.frame)?
        }
        _ => {
            let (segs, smaller): (Vec<kernel::PathSeg>, Vec<(usize, f64)>) = match &route.lengths {
                Some(lengths) => (solved(doc, route, &anchors, &placed, lengths, accepted.as_ref(), frame)?, Vec::new()),
                None => laid(route, &anchors, &placed, corner_radius)?,
            };
            if let Some(said) = smaller_corners_warning(route, corner_radius, &smaller) {
                *warning = Some(said);
            }
            let body = swept_cable_body(radius, &segs)?;
            if let Some(key) = key {
                let frame = key.frame;
                // Dropped after the lock: the cable another thread put meanwhile, or the oldest.
                let dropped =
                    CABLES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).put(key, (body.clone(), frame, smaller), CableKey::matches);
                drop(dropped);
            }
            body
        }
    };
    Ok(crate::lineage::pipe_tool(body, Loop2::circle(Vec2::ZERO, radius).segs.len()))
}

/// A route's centreline where the parts are placed now, for wires and a sheath to be laid along.
struct RoutePath {
    spans: Vec<kernel::PathSeg>,
    /// How far along it each anchor lies, in mm: one the route rounds past, halfway round its arc.
    stations: Vec<f64>,
    /// The corners rounded smaller than the corner radius asked for, each anchor and radius.
    smaller: Vec<(usize, f64)>,
}

/// The centreline [`single_tube_tool`] sweeps a tube along, with where on it the anchors are.
fn route_path(doc: &Document, route: &CableRoute, corner_radius: Option<f64>) -> Result<RoutePath> {
    let anchors = effective_anchors(doc, route)?;
    let placed = anchors.iter().enumerate().map(|(i, a)| placed_anchor(doc, route, i, a)).collect::<Result<Vec<_>>>()?;
    let Some(lengths) = &route.lengths else {
        let pose: Vec<Vec3> = placed.iter().map(|&(p, _)| p).collect();
        let (corners, smaller) = corners(route, &anchors, &pose, corner_radius)?;
        let (spans, stations) = laid_stations(&pose, &corners).map_err(|e| laid_error(&route.name, e))?;
        return Ok(RoutePath { spans, stations, smaller });
    };
    let accepted = route.accepted.as_ref().and_then(AcceptedInstallation::seed);
    let frame = first_part_frame(doc, &anchors, &placed);
    let shape = solved_shape(doc, route, &anchors, &placed, lengths, accepted.as_ref(), frame)?;
    let (spans, stations) = shape.arcs_and_stations(SWEEP_ARC_TURN).ok_or_else(|| too_sharp_to_sweep(route))?;
    Ok(RoutePath { spans, stations, smaller: Vec::new() })
}

/// Where the wires of `route` start, measured from the start of its centreline, where it branches
/// from a route with wires of its own: on the trunk's wires, as the trunk's Cable feature lays
/// them ([`CableRoute::wires_continued`]). Empty where there is no such trunk, or its wires cannot
/// be laid now, which its own feature says: the branch then starts packed.
fn wire_starts(doc: &Document, route: &CableRoute) -> Vec<Option<Vec3>> {
    // Up to the first trunk whose wires start packed, each with the anchor the one below leaves at.
    let mut trunks: Vec<(&CableRoute, usize)> = Vec::new();
    let mut below = route;
    while let Some((id, anchor)) = below.from.and_then(|from| doc.route_resolved_split(from)) {
        let seen = id == route.id || trunks.iter().any(|(trunk, _)| trunk.id == id);
        let Some(trunk) = doc.cable_route(id).filter(|trunk| !seen && !trunk.wires.is_empty()) else { break };
        trunks.push((trunk, anchor));
        below = trunk;
    }
    // Then back down, each laid from where the one above it has its wires.
    let mut starts = Vec::new();
    for (i, &(trunk, anchor)) in trunks.iter().enumerate().rev() {
        let branch = if i == 0 { route } else { trunks[i - 1].0 };
        starts = continued_from(doc, trunk, anchor, &starts, branch).unwrap_or_default();
    }
    starts
}

/// Where the wires of `branch` start that go on from `trunk`'s at its `anchor`, the trunk's own
/// laid from `starts`. `None` where the trunk cannot be laid, or the branch not placed.
fn continued_from(doc: &Document, trunk: &CableRoute, anchor: usize, starts: &[Option<Vec3>], branch: &CableRoute) -> Option<Vec<Option<Vec3>>> {
    let path = route_path(doc, trunk, doc.cable_corner_radius(trunk.id)).ok()?;
    let places = trunk.bundle().ok()??.places_at(&path.spans, starts, *path.stations.get(anchor)?).ok()?;
    let first = effective_anchors(doc, branch).ok()?.into_iter().next()?;
    let (from, _) = placed_anchor(doc, branch, 0, &first).ok()?;
    Some(branch.wires_continued(trunk, &places, from))
}

/// The bodies of a route with wires or a sheath: each wire in its colour (without wires, the one
/// cable of the route's `od`), then each sleeve and cuff of the sheath. The wires are laid by
/// [`solidcraft_feature_route::bundle`]; those of a branch start where the trunk has them.
fn bundle_tools(doc: &Document, route: &CableRoute, corner_radius: Option<f64>, warning: &mut Option<String>) -> Result<Vec<Traced>> {
    let failed = |why: String| invalid(format!("cable route `{}`: {why}", route.name));
    let core_od = route.core_od().map_err(failed)?;
    let path = route_path(doc, route, corner_radius)?;
    if let Some(said) = smaller_corners_warning(route, corner_radius, &path.smaller) {
        *warning = Some(said);
    }
    let rigor = kernel::rigor::for_design(doc.certify_geometry);
    let mut out = Vec::new();
    let bundle = route.bundle().map_err(failed)?;
    let starts = wire_starts(doc, route);
    if let Some(bundle) = &bundle {
        let laid = bundle.lay_along(&path.spans, &starts).map_err(|e| failed(e.to_string()))?;
        for ((wire, spec), spans) in route.wires.iter().zip(&bundle.wires).zip(&laid) {
            let (body, sides) =
                swept_round_body(None, spec.outer_od_mm() / 2.0, spans, rigor).map_err(|e| failed(format!("wire `{}`: {e}", wire.id)))?;
            let (rgb, name) = wire_color(&wire.color).map_or((UNKNOWN_COLOR, "Wire"), |c| (c.rgb, c.name));
            out.push(crate::lineage::pipe_tool(painted(body, rgb, name), sides));
        }
    } else {
        let radius = core_od / 2.0;
        out.push(crate::lineage::pipe_tool(swept_cable_body(radius, &path.spans)?, Loop2::circle(Vec2::ZERO, radius).segs.len()));
    }
    if let Some(sheath) = &route.sheath {
        let covers = cover_cores(sheath, bundle.as_ref(), core_od, &path.spans, &starts).map_err(|e| failed(format!("its sheath: {e}")))?;
        for (cover, core_od) in &covers {
            out.push(cover_tool(sheath, *core_od, cover, rigor).map_err(|e| failed(format!("its sheath: {e}")))?);
        }
    }
    Ok(out)
}

/// The sleeves and cuffs of `sheath` along `centreline`, each with how thick the core inside it
/// is: `core_od`, or more for a sleeve that wires of `bundle` come in under from their `starts`.
/// A cuff holds the end of its sleeve, so its core is the sleeve's.
fn cover_cores(
    sheath: &RouteSheath,
    bundle: Option<&BundleSpec>,
    core_od: f64,
    centreline: &[kernel::PathSeg],
    starts: &[Option<Vec3>],
) -> std::result::Result<Vec<(SheathSpan, f64)>, HarnessError> {
    let mut sleeve_od = core_od;
    let mut out = Vec::new();
    for cover in sheath.spec().spans(centreline)? {
        if let (SheathPart::Sleeve, Some(bundle)) = (cover.part, bundle) {
            sleeve_od = bundle.core_od_between_mm(centreline, starts, [cover.from, cover.to])?;
        }
        out.push((cover, sleeve_od));
    }
    Ok(out)
}

/// How thick the bodies of `route` are at the thickest where the parts are placed now (mm): its
/// [`CableRoute::widest_od`], or more where the wires of a branch start off its centreline, on the
/// trunk's. Such a wire counts as far out as it starts, whichever way the branch leaves the trunk,
/// so the number holds for a branch that turns on its split too.
pub fn cable_widest_od_now(doc: &Document, route: &CableRoute) -> Option<f64> {
    let widest = route.widest_od()?;
    let starts = wire_starts(doc, route);
    let Some(bundle) = route.bundle().ok()?.filter(|_| starts.iter().any(Option::is_some)) else { return Some(widest) };
    let reach = starts.iter().zip(&bundle.wires).filter_map(|(start, wire)| Some(2.0 * (*start)?.len() + wire.outer_od_mm()));
    let coming_in = reach.fold(widest, f64::max);
    let Some(sheath) = &route.sheath else { return Some(coming_in) };
    let core_od = route.core_od().ok()?;
    let covers = route_path(doc, route, doc.cable_corner_radius(route.id))
        .ok()
        .and_then(|path| cover_cores(sheath, Some(&bundle), core_od, &path.spans, &starts).ok());
    let outer = |part: SheathPart, core: f64| 2.0 * sheath.spec().radii_mm(part, core).1;
    Some(match covers {
        Some(covers) => covers.iter().map(|(cover, core)| outer(cover.part, *core)).fold(coming_in, f64::max),
        // No place to lay it in now: as if it covered them where they start.
        None => coming_in.max(outer(SheathPart::Cuff, coming_in)),
    })
}

/// How a wire is drawn whose colour code is not known, and a sleeve and a cuff without one (sRGB).
const UNKNOWN_COLOR: [u8; 3] = [40, 44, 52];
const SLEEVE_COLOR: [u8; 3] = [46, 48, 54];
const CUFF_COLOR: [u8; 3] = [24, 25, 29];

/// A sleeve or cuff of `sheath` round a core `core_od` thick.
fn cover_tool(sheath: &RouteSheath, core_od: f64, cover: &SheathSpan, rigor: kernel::rigor::Rigor) -> Result<Traced> {
    let (inner, outer) = sheath.spec().radii_mm(cover.part, core_od);
    let (rgb, name) = match cover.part {
        SheathPart::Sleeve => (sheath.color.as_deref().and_then(wire_color).map_or(SLEEVE_COLOR, |c| c.rgb), "Sheath"),
        SheathPart::Cuff => (CUFF_COLOR, "Heat-shrink cuff"),
    };
    let (body, sides) = swept_round_body(Some(inner), outer, &cover.spans, rigor)?;
    Ok(crate::lineage::pipe_tool(painted(body, rgb, name), sides))
}

/// `body` in a colour (sRGB) of this name.
fn painted(body: kernel::Body, rgb: [u8; 3], name: &str) -> kernel::Body {
    let paint = kernel::Paint { opacity: 1.0, faces: Vec::new(), name: Some(name.to_string()), layer: None };
    body.with_color(Some(rgb.map(|c| f32::from(c) / 255.0))).with_paint(Some(paint))
}

/// A wire, or with `inner` a sleeve, swept along `segs`, and how many sides its section has. Its
/// circle is two arcs, as a pipe's is; where that gives no body that passes its check (on a tight
/// helix, or where many short spans meet), the same circle is tried in 8 arcs, and in those turned
/// half an arc. Always along `segs` themselves: the error is the first's where none gives a body.
fn swept_round_body(inner: Option<f64>, outer: f64, segs: &[kernel::PathSeg], rigor: kernel::rigor::Rigor) -> Result<(kernel::Body, usize)> {
    let first = segs.first().ok_or_else(|| invalid("it has no length"))?;
    let (t, _) = first.tangents().ok_or_else(|| invalid("it has no direction at its start"))?;
    let plane = Plane::from_normal(first.start(), t).ok_or_else(|| invalid("its section plane"))?;
    let path = kernel::PointPath { pieces: vec![kernel::PointPiece::Spans(segs.to_vec())] };
    let sweep = |arcs: u32, phase: f64| -> Result<(kernel::Body, usize)> {
        let section = round_section(inner, outer, arcs, phase);
        let body = kernel::sweep_point_path_with(&plane, &section, &path, &kernel::SweepOptions::default())?;
        kernel::with_rigor(rigor, || kernel::check_kept(&body))?;
        Ok((body, section.outer.segs.len()))
    };
    sweep(2, 0.0).or_else(|refused| sweep(8, 0.0).or_else(|_| sweep(8, std::f64::consts::FRAC_PI_8)).map_err(|_| refused))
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

/// The salt a Cable feature whose route holds its cable's lengths adds to its fingerprint (a
/// saved model's old fingerprint is the new one XOR this; a test of a saved design reads it).
/// Such a cable is now solved in its first anchor's part's frame, where it was solved in the
/// world's, and can bow to its other side: a design saved before evaluates it once again, with
/// the changed-result note where it does.
#[doc(hidden)]
pub fn cable_part_frame_salt() -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    "cable-solved-in-part-frame".hash(&mut h);
    h.finish()
}

/// Whether `f` is a Cable feature whose route's shape is solved from its lengths
/// ([`cable_part_frame_salt`]); one laid along its anchors does not pick a side, and is not.
pub(super) fn solved_in_part_frame(doc: &Document, f: &Feature) -> bool {
    let FeatureKind::CableBody { route, .. } = &f.kind else { return false };
    doc.cable_routes.iter().any(|r| r.id == *route && r.lengths.is_some())
}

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
    let anchors = effective_anchors(doc, route)?;
    let placed = anchors.iter().enumerate().map(|(i, a)| placed_anchor(doc, route, i, a)).collect::<Result<Vec<_>>>()?;
    let normals = anchors.iter().map(|a| placed_normal(doc, a)).collect::<Vec<_>>();
    let (path, lay) = laid_ribbon(route, &anchors, &placed, &normals, corner_radius, warning)?;
    let body = swept_ribbon_body(&path, &lay, width, thickness).map_err(|e| invalid(format!("the flat cable of route `{name}`: {e}")))?;
    Ok(crate::lineage::pipe_tool(body, 4))
}

/// A flat cable along `route` through its placed anchors, its face held by `normals` (world),
/// its corners as [`corners`] rounds them. The errors name the route and the anchor.
fn laid_ribbon(
    route: &CableRoute,
    anchors: &[RouteAnchor],
    placed: &[(Vec3, Option<Vec3>)],
    normals: &[Option<Vec3>],
    corner_radius: Option<f64>,
    warning: &mut Option<String>,
) -> Result<(Vec<kernel::PathSeg>, Lay)> {
    let pose: Vec<Vec3> = placed.iter().map(|&(p, _)| p).collect();
    let (corners, smaller) = corners(route, anchors, &pose, corner_radius)?;
    if let Some(said) = smaller_corners_warning(route, corner_radius, &smaller) {
        *warning = Some(said);
    }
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

/// Effective anchors of `route`, including its inherited start anchor when it branches from a
/// parent route.
fn effective_anchors(doc: &Document, route: &CableRoute) -> Result<Vec<RouteAnchor>> {
    doc.route_effective_anchors(route).ok_or_else(|| {
        invalid(format!(
            "cable route `{}` branches from a parent route or anchor that is missing or forms a cycle: edit its `from` anchor",
            route.name
        ))
    })
}

/// The least-bending cable of `lengths` through the placed anchors, as tangent arcs through its
/// solved centreline: each anchor and evenly spaced points of each span between.
fn solved(
    doc: &Document,
    route: &CableRoute,
    anchors: &[RouteAnchor],
    placed: &[(Vec3, Option<Vec3>)],
    lengths: &[f64],
    seed: Option<&Shape>,
    frame: Option<Rigid3>,
) -> Result<Vec<kernel::PathSeg>> {
    swept_arcs(route, &solved_shape(doc, route, anchors, placed, lengths, seed, frame)?)
}

/// The solved cable of `route` as tangent arcs.
fn swept_arcs(route: &CableRoute, shape: &Shape) -> Result<Vec<kernel::PathSeg>> {
    shape.arcs(SWEEP_ARC_TURN).ok_or_else(|| too_sharp_to_sweep(route))
}

fn too_sharp_to_sweep(route: &CableRoute) -> DocError {
    invalid(format!("the shape of the cable of route `{}` turns too sharply to sweep where the parts are now", route.name))
}

/// The route's cable solved where `placed` puts its anchors: what the Cable feature sweeps,
/// what `route.accept` saves, and what a route check walks pose by pose. Seeded with the
/// installation the user accepted where the route holds one, so the solve follows the cable
/// the user installed; the errors name the route and its anchors. Solved in `frame`, the
/// first anchor's part ([`part_frame`]), where it is given.
pub fn solved_shape(
    doc: &Document,
    route: &CableRoute,
    anchors: &[RouteAnchor],
    placed: &[(Vec3, Option<Vec3>)],
    lengths: &[f64],
    seed: Option<&Shape>,
    frame: Option<Rigid3>,
) -> Result<Shape> {
    let anchors: Vec<ShapeAnchor> = anchors
        .iter()
        .zip(placed)
        .map(|(a, &(point, direction))| ShapeAnchor { point, hold: if a.slides { Hold::Sliding } else { Hold::Tied }, direction })
        .collect();
    let options = ShapeOptions { frame, ..ShapeOptions::default() };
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
        return match shape_along_guide(&anchors, lengths, seed, profile, options) {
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
    shape(&anchors, lengths, seed, options).map_err(free)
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
        .effective_od()
        .filter(|d| d.is_finite() && *d > 0.0)
        .map(|d| d / 2.0)
        .ok_or_else(|| broken("needs the cable's outside diameter to hold the centreline a cable radius off the surface"))?;
    let point = crate::apply_point(&m, support.point);
    let along = crate::apply_vector(&m, support.along);
    let normal = crate::apply_vector(&m, support.normal);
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
    let anchors = effective_anchors(doc, route)?;
    let placed = anchors.iter().enumerate().map(|(i, a)| placed_anchor(doc, route, i, a)).collect::<Result<Vec<_>>>()?;
    let solved = solved_shape(doc, route, &anchors, &placed, lengths, None, first_part_frame(doc, &anchors, &placed))?;
    Ok((solved, placed))
}

/// The centreline a Cable feature with `corner_radius` lays `route` along where the parts are
/// placed now, as points along it (`steps` to each rounded corner): the solved shape of a route
/// with lengths, the accepted installation followed as the body follows it, else the anchors with
/// their corners rounded.
pub fn cable_centreline_now(doc: &Document, route: &CableRoute, corner_radius: Option<f64>, steps: usize) -> Result<Vec<Vec3>> {
    let anchors = effective_anchors(doc, route)?;
    let placed = anchors.iter().enumerate().map(|(i, a)| placed_anchor(doc, route, i, a)).collect::<Result<Vec<_>>>()?;
    if let Some(lengths) = &route.lengths {
        let accepted = route.accepted.as_ref().and_then(AcceptedInstallation::seed);
        let frame = first_part_frame(doc, &anchors, &placed);
        return Ok(solved_shape(doc, route, &anchors, &placed, lengths, accepted.as_ref(), frame)?.points());
    }
    let pose: Vec<Vec3> = placed.iter().map(|&(p, _)| p).collect();
    let (corners, _) = corners(route, &anchors, &pose, corner_radius)?;
    solidcraft_feature_route::centreline(&pose, &corners, steps)
        .ok_or_else(|| invalid(format!("the rounded corners of cable route `{}` do not fit where the parts are now", route.name)))
}

/// The frame a cable is solved in: the part placed by `m` (its first anchor's), at `origin`
/// (that anchor's point). `None` where the placement does not keep three axes apart.
pub fn part_frame(m: &Mat, origin: Vec3) -> Option<Rigid3> {
    let [x, y] = [m[0], m[1]].map(|[x, y, z, _]| [x, y, z]);
    let [x, y, _] = cad_geom::frame::frame(x, y)?;
    Rigid3::frame(origin, Vec3::from(x), Vec3::from(y))
}

/// The frame a route's cable is solved in, with its effective `anchors` placed at `placed`.
fn first_part_frame(doc: &Document, anchors: &[RouteAnchor], placed: &[(Vec3, Option<Vec3>)]) -> Option<Rigid3> {
    let a = anchors.first()?;
    let m = anchor_frame(doc, &a.occurrence, a.component)?;
    part_frame(&m, placed.first()?.0)
}

/// The most Cable bodies kept to be moved again.
const CABLES_KEPT: usize = 128;

/// Cable bodies lately swept, each with the frame it was solved in and the corners it rounded
/// smaller than the feature's corner radius (each anchor and radius), which the warning names.
static CABLES: std::sync::Mutex<crate::end_plate::Recent<CableKey, (kernel::Body, Rigid3, Vec<(usize, f64)>)>> =
    std::sync::Mutex::new(crate::end_plate::Recent::new(CABLES_KEPT));

/// How near, in mm (and as a part of a unit direction), an anchor must sit where it sat
/// before, in its first anchor's part, for the cable to be the one before: rounding a
/// placement's turn leaves; far below anything the solve or the sweep resolves.
const SAME_PLACE: f64 = 1e-9;

/// What a cable's body is made from, in the frame of its first anchor's part: the route's own
/// numbers exactly, and its anchors where they sit in that frame. With the kernel, its rigor and
/// healing, as the end plates key theirs, and in tests the thread.
struct CableKey {
    bits: Vec<u64>,
    /// Each anchor's point, and its direction where it has one, in the frame.
    local: Vec<(Vec3, Option<Vec3>)>,
    /// Where the frame is now: not compared, it says where to move the cable to.
    frame: Rigid3,
    made_by: crate::kernel_stamp::KernelKey,
    rigor: kernel::rigor::Rigor,
    heals: bool,
    #[cfg(test)]
    thread: std::thread::ThreadId,
}

impl CableKey {
    fn of(
        route: &CableRoute,
        anchors: &[RouteAnchor],
        radius: f64,
        corner_radius: Option<f64>,
        placed: &[(Vec3, Option<Vec3>)],
        frame: Rigid3,
    ) -> CableKey {
        let mut bits = vec![radius.to_bits(), corner_radius.map_or(u64::MAX, f64::to_bits)];
        match &route.lengths {
            Some(lengths) => {
                bits.push(1);
                bits.extend(lengths.iter().map(|l| l.to_bits()));
            }
            None => bits.push(0),
        }
        for a in anchors {
            bits.extend([u64::from(a.slides), u64::from(a.round), a.radius.map_or(u64::MAX, f64::to_bits)]);
        }
        let back = frame.inverse();
        let local = placed.iter().map(|&(p, d)| (back.point(p), d.map(|d| back.vector(d)))).collect();
        CableKey {
            bits,
            local,
            frame,
            made_by: crate::kernel_stamp::KernelKey::here(),
            rigor: kernel::rigor::rigor(),
            heals: kernel::heals_tolerance_defects(),
            #[cfg(test)]
            thread: std::thread::current().id(),
        }
    }

    fn matches(&self, other: &CableKey) -> bool {
        let near = |a: Vec3, b: Vec3| (a - b).len() <= SAME_PLACE;
        #[cfg(test)]
        if self.thread != other.thread {
            return false;
        }
        self.bits == other.bits
            && self.made_by == other.made_by
            && self.rigor == other.rigor
            && self.heals == other.heals
            && self.local.len() == other.local.len()
            && self.local.iter().zip(&other.local).all(|(&(p, d), &(q, e))| {
                near(p, q)
                    && match (d, e) {
                        (Some(d), Some(e)) => near(d, e),
                        (None, None) => true,
                        _ => false,
                    }
            })
    }
}

/// A rigid motion as a placement matrix: its axes the columns, its shift the move.
fn rigid_mat(r: &Rigid3) -> Mat {
    let column = |v: Vec3, w: f64| [v.x, v.y, v.z, w];
    [column(r.x, 0.0), column(r.y, 0.0), column(r.z, 0.0), column(r.shift, 1.0)]
}

/// `body`, swept where its frame was `then`, moved with the frame to `now`.
fn moved(body: &kernel::Body, then: Rigid3, now: Rigid3) -> Result<kernel::Body> {
    if then == now {
        return Ok(body.clone());
    }
    Ok(kernel::transform_matrix(body, rigid_mat(&then.inverse().then(&now)))?)
}

/// The cable along its placed anchors: straight between them, round at each corner it rounds,
/// and with `corner_radius` round at each other corner it turns at, as large as fits up to that
/// radius (with the corners rounded smaller, each anchor and radius). A corner it turns without
/// rounding, or rounds more widely than its spans hold, is the feature's error, naming the
/// anchor: a tube swept through either would not keep the route.
fn laid(
    route: &CableRoute,
    anchors: &[RouteAnchor],
    placed: &[(Vec3, Option<Vec3>)],
    corner_radius: Option<f64>,
) -> Result<(Vec<kernel::PathSeg>, Vec<(usize, f64)>)> {
    let pose: Vec<Vec3> = placed.iter().map(|&(p, _)| p).collect();
    let (corners, smaller) = corners(route, anchors, &pose, corner_radius)?;
    Ok((laid_arcs(&pose, &corners).map_err(|e| laid_error(&route.name, e))?, smaller))
}

/// The corners a cable's body rounds along `pose`, each its anchor and radius: the route's own
/// rounded corners, and with `corner_radius` every other corner it turns at, as large as fits up
/// to that radius, and those rounded smaller ([`body_corners`]; [`smaller_corners_warning`]).
fn corners(route: &CableRoute, anchors: &[RouteAnchor], pose: &[Vec3], corner_radius: Option<f64>) -> Result<(Vec<(usize, f64)>, Vec<(usize, f64)>)> {
    let corners: Vec<(usize, f64)> = anchors.iter().enumerate().filter_map(|(i, a)| a.round.then_some((i, a.radius?))).collect();
    let Some(radius) = corner_radius else { return Ok((corners, Vec::new())) };
    body_corners(pose, &corners, radius)
        .ok_or_else(|| invalid(format!("the Cable feature of route `{}` needs a corner radius above 0 mm", route.name)))
}

/// The warning naming the corners of `route` its Cable feature rounds smaller than its
/// `corner_radius`, each anchor and the radius it is rounded at; none where none is.
fn smaller_corners_warning(route: &CableRoute, corner_radius: Option<f64>, smaller: &[(usize, f64)]) -> Option<String> {
    let radius = corner_radius.filter(|_| !smaller.is_empty())?;
    let at: Vec<String> = smaller.iter().map(|&(i, r)| format!("anchor {} at {r:.2} mm", i + 1)).collect();
    Some(format!(
        "cable route `{}`: the corner radius of {radius} mm does not fit every corner where the parts are now, so the body rounds smaller there: {}",
        route.name,
        at.join(", ")
    ))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn anchor(point: Vec3, direction: Option<Vec3>) -> RouteAnchor {
        RouteAnchor {
            occurrence: vec![7],
            component: 2,
            point,
            radius: None,
            round: false,
            direction,
            slides: false,
            normal: None,
            sources: Vec::new(),
        }
    }

    /// The cable a part carries, solved in the part's frame, is the cable before moved with the
    /// part: the key says so for anchors that sit as before in it (and not for one a micron
    /// off, nor another length), and the moved body is the body swept there afresh.
    #[test]
    fn a_cable_whose_anchors_sit_as_before_on_its_part_is_moved_with_it() {
        let local = [(v(0.0, 0.0, 0.0), None), (v(20.0, 0.0, 0.0), Some(v(1.0, 0.5, 0.3))), (v(30.0, 10.0, 0.0), None)];
        let route = CableRoute {
            id: 1,
            name: "Loop".into(),
            anchors: local.iter().map(|&(p, d)| anchor(p, d)).collect(),
            from: None,
            od: Some(3.0),
            lengths: Some(vec![30.0, 20.0]),
            section: None,
            support: None,
            accepted: None,
            wires: Vec::new(),
            lay: None,
            sheath: None,
        };
        let home = Rigid3::IDENTITY;
        let [x, y, _] = cad_geom::frame::frame([0.3, -0.8, 0.5], [0.9, 0.4, 0.1]).unwrap();
        let turn = Rigid3::frame(v(40.0, -7.0, 3.0), Vec3::from(x), Vec3::from(y)).unwrap();
        let placed = |f: Rigid3| local.iter().map(|&(p, d)| (f.point(p), d.map(|d| f.vector(d)))).collect::<Vec<_>>();
        let lengths = [30.0, 20.0];
        let doc = Document::default();
        let body = |f: Rigid3| swept_cable_body(1.5, &solved(&doc, &route, &route.anchors, &placed(f), &lengths, None, Some(f)).unwrap()).unwrap();
        let key = |f: Rigid3, at: &[(Vec3, Option<Vec3>)]| CableKey::of(&route, &route.anchors, 1.5, None, at, f);
        assert!(key(home, &placed(home)).matches(&key(turn, &placed(turn))));
        let probe = kernel::held_kernel::WorkKernel::only(std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel));
        assert!(!key(home, &placed(home)).matches(&probe.run(|| key(home, &placed(home)))), "another kernel's cable");
        let mut nudged = placed(turn);
        nudged[2].0 += v(0.0, 0.0, 1e-6);
        assert!(!key(home, &placed(home)).matches(&key(turn, &nudged)), "a micron off is another cable");
        let longer = CableRoute { lengths: Some(vec![31.0, 20.0]), ..route.clone() };
        assert!(!key(home, &placed(home)).matches(&CableKey::of(&longer, &longer.anchors, 1.5, None, &placed(turn), turn)));
        let moved = moved(&body(home), home, turn).unwrap();
        let (moved, fresh) = (kernel::measure_mass(&moved).unwrap(), kernel::measure_mass(&body(turn)).unwrap());
        assert!((moved.volume - fresh.volume).abs() < 1e-6 * fresh.volume, "{} vs {}", moved.volume, fresh.volume);
        assert!((moved.centroid - fresh.centroid).len() < 1e-6, "{:?} vs {:?}", moved.centroid, fresh.centroid);
    }
}
