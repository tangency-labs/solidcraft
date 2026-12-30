//! A Cable feature's body ([`FeatureKind::CableBody`]): its saved route's outside diameter swept
//! along the cable where the parts are placed now. A route that holds its cable's lengths lays
//! the cable as the least-bending curve of those lengths through its anchors
//! ([`solidcraft_feature_route::shape`]), swept along tangent circular arcs fitted to it; a route
//! without lays it along its anchors, straight between them and round at the corners it rounds
//! ([`solidcraft_feature_route::laid_stations`]); a Cable feature with a corner radius also rounds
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

use super::*;
use crate::ports::{AnchorOn, Port};
use crate::routes::{AcceptedInstallation, CableRoute, RouteAnchor, RouteLay, RouteSection, RouteSheath, RouteSpanConductors};
use cad_geom::harness_bundle::{SheathPart, Spine, path_part, sheath_spans, split_places};
use cad_geom::harness_route::{
    BranchIncident, SplineAnchor, align_branch_tangent, branch_incident, branch_tangent, port_spline_anchor, sample_path_spans,
    tangent_spline_path_with_stations,
};
use cad_geom::ribbon::{Lay, Station};
use solidcraft_feature_route::bundle::{
    BundleEnd, BundleLay, BundleSpec, CONDUCTOR_GAP_MM, LaidBundle, PinFan, PinLayout, lay_bundle, required_bend_radius_mm,
};
use solidcraft_feature_route::netlist::ConnectorMeta;
use solidcraft_feature_route::shape::{Hold, Rigid3, SWEEP_ARC_TURN, Shape, ShapeAnchor, ShapeError, ShapeOptions, shape};
use solidcraft_feature_route::wire_table::color_info;
use solidcraft_feature_route::{LaidError, RibbonLaidError, RoundedOutcome, Sharp, Unrounded, body_corners, laid_stations};

fn invalid(why: impl Into<String>) -> DocError {
    DocError::Invalid(why.into())
}

/// The body or bodies of Cable feature `f` along route `route`, rounding the corners a route
/// without lengths leaves sharp at `corner_radius` where the feature gives one; `warning` names
/// the corners rounded smaller to fit.
///
/// Standalone single-tube and ribbon routes return a single body as before. Multi-conductor
/// or sheathed routes return colour-coded individual conductor tubes plus peelable outer sheath
/// sleeves and heat-shrink end cuffs.
pub(super) fn tools(doc: &Document, f: &Feature, route_id: u64, corner_radius: Option<f64>, warning: &mut Option<String>) -> Result<Vec<Traced>> {
    if f.component != 0 {
        return Err(invalid("a cable's body is made in the top assembly, where its route's anchors are placed"));
    }
    let route = doc.cable_routes.iter().find(|r| r.id == route_id).ok_or_else(|| invalid("the cable route this body follows was deleted"))?;
    if let Some(RouteSection::Ribbon { width, thickness }) = route.section {
        return Ok(vec![ribbon_tool(doc, route, width, thickness, corner_radius, warning)?]);
    }
    let span_conductors = doc.route_span_conductors(route);
    if !span_conductors.is_empty() || route.sheath.is_some() {
        return bundle_tools(doc, route, &span_conductors, corner_radius, warning);
    }
    Ok(vec![single_tube_tool(doc, route, corner_radius, warning)?])
}

/// Evaluated centerline path of a route, shared across `CableBody`, `route.list`, `route.check`,
/// `route.bom`, `route.wireviz.sync`, `route.nailboard.export`, `route.guide.export`, and
/// `CableJunctions`.
#[derive(Clone, Debug)]
pub struct EvaluatedRoutePath {
    pub spans: Vec<kernel::PathSeg>,
    /// How far along the path each anchor lies (mm): one whose corner is rounded, at the middle of
    /// its arc.
    pub anchor_stations: Vec<f64>,
    /// Corners rounded smaller than `corner_radius` when laid as straight+arcs.
    pub smaller_corners: Vec<(usize, f64)>,
}

impl EvaluatedRoutePath {
    /// Total 3D arc length of `spans` (mm).
    pub fn total_length_mm(&self) -> f64 {
        self.anchor_stations.last().copied().unwrap_or(0.0)
    }

    /// How far along the path (mm) anchors `start` and `end` lie.
    pub fn stations(&self, start: usize, end: usize) -> Option<(f64, f64)> {
        Some((*self.anchor_stations.get(start)?, *self.anchor_stations.get(end)?))
    }

    /// The part of the path between anchors `start` and `end`. The whole path is laid once and cut,
    /// so the parts a split route is made of meet and add up to the length the whole has.
    ///
    /// # Errors
    ///
    /// Anchors the path does not have, or with no cable between them.
    pub fn between(&self, start: usize, end: usize) -> Result<Vec<kernel::PathSeg>> {
        if start == 0 && end + 1 == self.anchor_stations.len() {
            return Ok(self.spans.clone());
        }
        let (from, to) = self.stations(start, end).ok_or_else(|| invalid(format!("the cable has no anchors {} to {}", start + 1, end + 1)))?;
        path_part(&self.spans, from, to).map_err(|e| invalid(format!("the cable between anchors {} and {}: {e}", start + 1, end + 1)))
    }
}

/// Trunk directions at breakout branch splits, by the split's node id
/// ([`Document::route_anchor_node_id`]).
pub type BranchTangents = std::collections::BTreeMap<String, Vec3>;

/// Compute canonical G1 trunk tangents at every breakout branch split node across
/// `doc.cable_routes`, placing occurrences via `mat_of`.
pub fn document_branch_tangents(doc: &Document, mat_of: &dyn Fn(&[u64]) -> Option<Mat>) -> BranchTangents {
    branch_tangents_of(doc, &doc.cable_routes.iter().collect::<Vec<_>>(), mat_of)
}

/// [`document_branch_tangents`] at the splits `route` runs through: only the routes of its tree
/// ([`Document::route_tree`]) meet there, so this is all its own path reads.
pub fn route_branch_tangents(doc: &Document, route: &CableRoute, mat_of: &dyn Fn(&[u64]) -> Option<Mat>) -> BranchTangents {
    let tree: Vec<&CableRoute> = doc.route_tree(route).into_iter().filter_map(|id| doc.cable_route(id)).collect();
    branch_tangents_of(doc, &tree, mat_of)
}

fn branch_tangents_of(doc: &Document, routes: &[&CableRoute], mat_of: &dyn Fn(&[u64]) -> Option<Mat>) -> BranchTangents {
    let split_nodes: std::collections::BTreeSet<(u64, usize)> =
        routes.iter().filter_map(|r| r.from.and_then(|f| doc.route_resolved_split(f))).collect();
    if split_nodes.is_empty() {
        return BranchTangents::new();
    }
    let anchor_world = |a: &RouteAnchor| -> Option<Vec3> {
        if a.occurrence.is_empty() { Some(a.point) } else { mat_of(&a.occurrence).map(|m| crate::apply_point(&m, a.point)) }
    };
    let anchor_spline_pt = |a: &RouteAnchor, pt: Vec3| -> Vec3 {
        if let Some(AnchorOn::Port(pid)) = a.on
            && let Some(port) = doc.port(pid)
            && let Some(exit) = turned_by(mat_of, &port.occurrence, port.exit_dir)
        {
            return port_spline_anchor(pt, exit, port.stub_mm());
        }
        pt
    };

    let mut incidents: std::collections::BTreeMap<String, Vec<BranchIncident>> = std::collections::BTreeMap::new();
    for &route in routes {
        let Some(effective) = doc.route_effective_anchors(route).filter(|e| e.len() >= 2) else { continue };
        let Some(pts): Option<Vec<Vec3>> = effective.iter().map(anchor_world).collect() else { continue };
        let at = |i: usize| effective.get(i).zip(pts.get(i).copied());
        let last = effective.len() - 1;
        let mut cuts = vec![0usize];
        cuts.extend(doc.route_split_indices(route));
        cuts.push(last);
        cuts.dedup();
        let od = doc.effective_route_od(route).unwrap_or(4.0).max(1.0);
        let span_conds = doc.route_span_conductors(route);
        for pair in cuts.windows(2) {
            let &[start_i, end_i] = pair else { continue };
            let (Some((start, from)), Some((end, to))) = (at(start_i), at(end_i)) else { continue };
            let wc = span_conds.iter().find(|sp| sp.start_anchor <= start_i && sp.end_anchor >= end_i).map_or(0, |sp| sp.conductors.len());
            let weight = od * od + (wc as f64) * 4.0;
            if start.on.is_none() && (split_nodes.contains(&(route.id, start_i)) || (start_i == 0 && route.from.is_some())) {
                let target = if end_i > start_i + 1 { at(start_i + 1).map_or(to, |(_, p)| p) } else { anchor_spline_pt(end, to) };
                if let Some(inc) = branch_incident(from, target, weight) {
                    incidents.entry(doc.route_anchor_node_id(route, &effective, start_i)).or_default().push(inc);
                }
            }
            if end.on.is_none() && split_nodes.contains(&(route.id, end_i)) {
                let target = if end_i > start_i + 1 { at(end_i - 1).map_or(from, |(_, p)| p) } else { anchor_spline_pt(start, from) };
                if let Some(inc) = branch_incident(to, target, weight) {
                    incidents.entry(doc.route_anchor_node_id(route, &effective, end_i)).or_default().push(inc);
                }
            }
        }
    }
    incidents.into_iter().filter_map(|(nid, incs)| branch_tangent(&incs).map(|t| (nid, t))).collect()
}

/// `d` turned as the part at `occ` is placed; `None` where it is not.
fn turned_by(mat_of: &dyn Fn(&[u64]) -> Option<Mat>, occ: &[u64], d: Vec3) -> Option<Vec3> {
    if occ.is_empty() {
        return Some(d);
    }
    let m = mat_of(occ)?;
    Some(crate::apply_point(&m, d) - crate::apply_point(&m, Vec3::ZERO))
}

/// Build [`SplineAnchor`] inputs for every anchor of `effective`, placed at `placed` (same
/// indexing).
fn build_spline_anchors(
    doc: &Document,
    route: &CableRoute,
    effective: &[RouteAnchor],
    placed: &[(Vec3, Option<Vec3>)],
    branch_tangents: &BranchTangents,
    mat_of: &dyn Fn(&[u64]) -> Option<Mat>,
) -> Vec<SplineAnchor> {
    let last = effective.len().saturating_sub(1);
    let point_at = |i: usize| placed.get(i).map(|&(p, _)| p);
    let hint_at = |i: usize| placed.get(i).and_then(|&(_, d)| d);
    let held = |a: &RouteAnchor, idx: usize, point: Vec3, placed_dir: Option<Vec3>| {
        let (is_first, is_last) = (idx == 0, idx == last);
        let free = SplineAnchor { point, tangent: placed_dir, stub_mm: 0.0, auto_flip_tangent: false, is_branch: false };
        match a.on {
            Some(AnchorOn::Port(pid)) => {
                if !(is_first || is_last) {
                    return free;
                }
                let port = doc.port(pid);
                let stub_mm = port.map_or(0.0, Port::stub_mm);
                let tangent = placed_dir.or_else(|| {
                    let exit = port.and_then(|p| turned_by(mat_of, &p.occurrence, p.exit_dir))?;
                    Some(if is_first { exit } else { exit * -1.0 })
                });
                SplineAnchor { tangent, stub_mm, ..free }
            }
            Some(AnchorOn::Clip { id, .. }) => {
                let stub_mm = if is_first || is_last { 0.0 } else { doc.route_clip(id).map_or(0.0, |c| c.width_mm.max(0.0)) };
                SplineAnchor { stub_mm, auto_flip_tangent: true, ..free }
            }
            None => {
                let trunk = placed_dir.is_none().then(|| branch_tangents.get(&doc.route_anchor_node_id(route, effective, idx))).flatten();
                let Some(&trunk) = trunk else { return free };
                let before = idx.checked_sub(1).and_then(point_at).unwrap_or(point);
                let after = point_at(idx + 1).unwrap_or(point);
                let hint = if is_first {
                    hint_at(last)
                } else if is_last {
                    hint_at(0)
                } else {
                    None
                };
                SplineAnchor { tangent: Some(align_branch_tangent(trunk, after - before, hint)), is_branch: true, ..free }
            }
        }
    };
    effective.iter().zip(placed).enumerate().map(|(idx, (a, &(point, dir)))| held(a, idx, point, dir)).collect()
}

/// The bend radius `route`'s cable asks for, which its spline's branches are drawn to.
fn route_bend_radius(doc: &Document, route: &CableRoute) -> f64 {
    let od = doc.effective_route_od(route).unwrap_or(4.0);
    let covering = route.sheath.as_ref().map(RouteSheath::to_covering_spec);
    let factor = route.min_bend_factor.unwrap_or(if route.is_dynamic { 6.0 } else { 4.0 });
    required_bend_radius_mm(od, covering.as_ref(), factor, None)
}

/// Lay the whole of `route` through its `effective` anchors where they are `placed`: the solved
/// shape of a route that holds its cable's lengths, a smooth C¹ tangent spline where
/// [`Document::route_uses_spline`], and straight lines with rounded corners otherwise, with
/// `corner_radius` at the corners the route leaves sharp. `sharp` says whether a corner left
/// unrounded still is refused.
///
/// # Errors
///
/// `placed` that does not match `effective`, lengths the cable cannot take, a spline with no
/// length, or corners the route cannot round.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_route(
    doc: &Document,
    route: &CableRoute,
    effective: &[RouteAnchor],
    placed: &[(Vec3, Option<Vec3>)],
    branch_tangents: &BranchTangents,
    mat_of: &dyn Fn(&[u64]) -> Option<Mat>,
    corner_radius: Option<f64>,
    sharp: Sharp,
) -> Result<EvaluatedRoutePath> {
    if placed.len() != effective.len() || effective.len() < 2 {
        return Err(invalid(format!("cable route `{}` needs two anchors, each where its part is placed", route.name)));
    }
    if let Some(lengths) = &route.lengths {
        let accepted = route.accepted.as_ref().and_then(AcceptedInstallation::seed);
        let frame = effective.first().zip(placed.first()).and_then(|(a, p)| part_frame(&mat_of(&a.occurrence)?, p.0));
        let shape = solved_shape(route, effective, placed, lengths, accepted.as_ref(), frame)?;
        return shape_path(route, &shape);
    }
    if doc.route_uses_spline(route, effective) {
        let anchors = build_spline_anchors(doc, route, effective, placed, branch_tangents, mat_of);
        let path = tangent_spline_path_with_stations(&anchors, route_bend_radius(doc, route))
            .map_err(|e| invalid(format!("cable route `{}`: {e}", route.name)))?;
        return Ok(EvaluatedRoutePath { spans: path.spans, anchor_stations: path.anchor_stations, smaller_corners: Vec::new() });
    }
    let pose: Vec<Vec3> = placed.iter().map(|&(p, _)| p).collect();
    let (corners, smaller_corners) = corners(route, effective, &pose, corner_radius)?;
    let (spans, anchor_stations) = laid_stations(&pose, &corners, sharp).map_err(|e| laid_error(&route.name, e))?;
    Ok(EvaluatedRoutePath { spans, anchor_stations, smaller_corners })
}

/// A solved cable as the tangent arcs it is swept along, with its anchors between its spans.
fn shape_path(route: &CableRoute, shape: &Shape) -> Result<EvaluatedRoutePath> {
    let spans = shape
        .arcs(SWEEP_ARC_TURN)
        .ok_or_else(|| invalid(format!("the shape of the cable of route `{}` turns too sharply to sweep where the parts are now", route.name)))?;
    // The arcs run a little off the length they were fitted to.
    let swept: f64 = spans.iter().filter_map(cad_geom::path::PathSpan::length).sum();
    let solved: f64 = shape.spans.iter().map(|s| s.length_mm).sum();
    let mut anchor_stations = vec![0.0];
    let mut at = 0.0;
    for span in &shape.spans {
        at += span.length_mm;
        anchor_stations.push(at * swept / solved.max(f64::MIN_POSITIVE));
    }
    Ok(EvaluatedRoutePath { spans, anchor_stations, smaller_corners: Vec::new() })
}

/// The corner radius the body of `route` rounds the corners at that the route leaves sharp: the
/// Cable feature's `corner_radius`, or the usual one of a route split into bundles, whose
/// conductors cannot turn at a point.
pub fn route_body_corner(
    doc: &Document,
    route: &CableRoute,
    anchors: &[RouteAnchor],
    conductors: &[RouteSpanConductors],
    corner_radius: Option<f64>,
) -> Option<f64> {
    let split = conductors.iter().any(|span| span.start_anchor > 0 || span.end_anchor + 1 < anchors.len());
    corner_radius.or_else(|| split.then(|| (3.0 * doc.effective_route_od(route).unwrap_or(4.0)).max(6.0)))
}

/// Where each wire passes each place bundles meet, from that place: by the place's node id
/// ([`Document::route_anchor_node_id`]) and the wire's id.
pub type SplitPlaces = std::collections::BTreeMap<String, std::collections::BTreeMap<String, Vec3>>;

/// Where the netlist's wires pass the places `route` meets other bundles at, or is split itself.
/// Every bundle there takes the places from here, so a wire ends in one where it goes on in the
/// next. A place between bundles with no direction of its own is left out.
pub fn route_split_places(doc: &Document, route: &CableRoute, mat_of: &dyn Fn(&[u64]) -> Option<Mat>) -> SplitPlaces {
    use std::collections::{BTreeMap, BTreeSet};
    let mut out = SplitPlaces::new();
    let Some(wiring) = doc.route_wiring() else { return out };
    // The wires that pass each node, with their radii, and how many bundles end there.
    let mut nodes: BTreeMap<&str, (usize, BTreeMap<String, f64>)> = BTreeMap::new();
    let mut own: BTreeSet<&str> = BTreeSet::new();
    for edge in &wiring.edges {
        let Some(on) = wiring.segments.get(&edge.segment_id).and_then(|&(id, ..)| doc.cable_route(id)) else { continue };
        let Some(wires) = wiring.assignment.per_segment.get(&edge.segment_id).filter(|w| !w.is_empty() && on.wires.is_empty()) else { continue };
        for node in edge.nodes.iter().map(String::as_str).filter(|n| !n.starts_with("port:")) {
            let (ends, radii) = nodes.entry(node).or_default();
            *ends += 1;
            radii.extend(wires.iter().map(|w| (w.wire_id(), 0.5 * w.conductor().od_mm())));
            if on.id == route.id {
                own.insert(node);
            }
        }
    }
    let tangents = route_branch_tangents(doc, route, mat_of);
    for (node, (ends, radii)) in nodes {
        if ends < 2 || !own.contains(node) {
            continue;
        }
        let clip = node.strip_prefix("clip:").and_then(|id| doc.route_clip(id.parse().ok()?));
        let along = tangents.get(node).copied().or_else(|| clip.and_then(|c| turned_by(mat_of, &c.occurrence, c.axis)));
        let sizes: Vec<f64> = radii.values().copied().collect();
        if let Some(places) = along.and_then(|t| split_places(t, &sizes, CONDUCTOR_GAP_MM).ok()) {
            out.insert(node.to_string(), radii.into_keys().zip(places).collect());
        }
    }
    out
}

/// The conductors and sheath of `span` laid along its part of `path`, the whole of `route` as
/// [`evaluate_route`] lays it: from the pins of the connectors at its ends, and at each place it
/// meets other bundles as `places` ([`route_split_places`]) puts its wires there.
///
/// # Errors
///
/// A part the conductors cannot follow or fan out along.
pub fn laid_route_span(
    doc: &Document,
    route: &CableRoute,
    anchors: &[RouteAnchor],
    path: &EvaluatedRoutePath,
    span: &RouteSpanConductors,
    places: &SplitPlaces,
    mat_of: &dyn Fn(&[u64]) -> Option<Mat>,
) -> Result<LaidBundle> {
    let segs = path.between(span.start_anchor, span.end_anchor)?;
    let (from, to) = path.stations(span.start_anchor, span.end_anchor).unwrap_or((0.0, path.total_length_mm()));
    let sheath = route.sheath.as_ref().map(|s| s.to_sheath_spec().within(from, to, path.total_length_mm()));
    let max_stub = 0.35 * (to - from);
    let end = |index: usize, pins: &[Option<u32>]| -> Option<BundleEnd> {
        if let Some(fan) = anchors.get(index).and_then(|a| port_pin_fan(doc, a, pins, max_stub, mat_of)) {
            return Some(BundleEnd::Pins(fan));
        }
        if !route.wires.is_empty() {
            return None;
        }
        let here = places.get(&doc.route_anchor_node_id(route, anchors, index))?;
        span.conductors.iter().map(|c| here.get(&c.wire_id).copied()).collect::<Option<Vec<_>>>().map(BundleEnd::Places)
    };
    let (start, end) = (end(span.start_anchor, &span.from_pins), end(span.end_anchor, &span.to_pins));
    let hints: Vec<&str> = span.cable_hints.iter().map(String::as_str).collect();
    lay_bundle(&BundleSpec {
        spine: &segs,
        conductors: &span.conductors,
        lay: route.lay.map_or(BundleLay::Auto, RouteLay::to_bundle_lay),
        hints: &hints,
        start: start.as_ref(),
        end: end.as_ref(),
        sheath: sheath.as_ref(),
        dynamic: route.is_dynamic,
    })
    .map_err(|e| invalid(format!("cable route `{}` bundle: {e}", route.name)))
}

fn single_tube_tool(doc: &Document, route: &CableRoute, corner_radius: Option<f64>, warning: &mut Option<String>) -> Result<Traced> {
    let radius = route
        .od
        .filter(|d| d.is_finite() && *d > 0.0)
        .map(|d| d / 2.0)
        .ok_or_else(|| invalid(format!("cable route `{}` needs the cable's outside diameter for its body", route.name)))?;
    let anchors = effective_anchors(doc, route)?;
    let placed = anchors.iter().enumerate().map(|(i, a)| placed_anchor(doc, route, i, a)).collect::<Result<Vec<_>>>()?;
    let frame = first_part_frame(doc, &anchors, &placed);
    let uses_spline = doc.route_uses_spline(route, &anchors);
    let mat_of = |occ: &[u64]| doc.placement_frame(occ).ok();
    let branch_tangents = if uses_spline { route_branch_tangents(doc, route, &mat_of) } else { BranchTangents::new() };
    let rigor = kernel::rigor::for_design(doc.certify_geometry);
    let spline = uses_spline.then(|| SplineKey {
        anchors: build_spline_anchors(doc, route, &anchors, &placed, &branch_tangents, &mat_of),
        bend_radius: route_bend_radius(doc, route),
        rigor,
    });
    // Where the user accepted an installation, the body follows it: a fold with two mirror
    // shapes lays the side the user installed, wherever the design was moved from. That seed
    // is in the world, so such a cable is never one moved from before.
    let key =
        frame.filter(|_| route.accepted.is_none()).map(|frame| CableKey::of(route, &anchors, radius, corner_radius, &placed, spline.as_ref(), frame));
    let kept = key.as_ref().and_then(|key| CABLES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(|k| k.matches(key)));
    let (body, seg_count) = match (kept, &key) {
        (Some((body, then, smaller, seg_count)), Some(key)) => {
            // The corners rounded smaller, named for this route: another route of the same
            // numbers can have put the body.
            if let Some(said) = smaller_corners_warning(route, corner_radius, &smaller) {
                *warning = Some(said);
            }
            (moved(&body, then, key.frame)?, seg_count)
        }
        _ => {
            let path = evaluate_route(doc, route, &anchors, &placed, &branch_tangents, &mat_of, corner_radius, Sharp::Refused)?;
            let (segs, smaller) = (path.spans, path.smaller_corners);
            if let Some(said) = smaller_corners_warning(route, corner_radius, &smaller) {
                *warning = Some(said);
            }
            let (body, seg_count) = if uses_spline {
                swept_wire_body_checked(radius, &segs, rigor)?
            } else {
                (swept_cable_body(radius, &segs)?, Loop2::circle(Vec2::ZERO, radius).segs.len())
            };
            if let Some(key) = key {
                let frame = key.frame;
                // Dropped after the lock: the cable another thread put meanwhile, or the oldest.
                let dropped = CABLES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).put(
                    key,
                    (body.clone(), frame, smaller, seg_count),
                    CableKey::matches,
                );
                drop(dropped);
            }
            (body, seg_count)
        }
    };
    Ok(crate::lineage::pipe_tool(body, seg_count))
}

/// Paint a swept body with an sRGB colour and optional paint name.
fn paint_body(body: kernel::Body, rgb: [u8; 3], name: Option<&str>) -> kernel::Body {
    let color = [f32::from(rgb[0]) / 255.0, f32::from(rgb[1]) / 255.0, f32::from(rgb[2]) / 255.0];
    let paint = kernel::Paint { opacity: 1.0, faces: Vec::new(), name: name.map(str::to_string), layer: None };
    body.with_color(Some(color)).with_paint(Some(paint))
}

/// Exact `n`-arc circle profile rotated by `phase` radians, used when a single-circle sweep
/// folds or gives a body that fails its check on a 3D curved or helical conductor path.
fn circle_loop_narcs(radius: f64, n: u32, phase: f64, ccw: bool) -> Loop2 {
    let full = if ccw { std::f64::consts::TAU } else { -std::f64::consts::TAU };
    let step = full / f64::from(n);
    Loop2 { segs: (0..n).map(|i| kernel::api::Seg2::Arc { center: Vec2::ZERO, radius, start: phase + f64::from(i) * step, sweep: step }).collect() }
}

/// Build a solid circular or hollow annular `Region2` using `n` equal arcs starting at `phase`.
fn round_region_narcs(r_in: Option<f64>, r_out: f64, n: u32, phase: f64) -> Region2 {
    Region2 {
        outer: circle_loop_narcs(r_out, n, phase, true),
        holes: r_in.map(|ri| vec![circle_loop_narcs(ri, n, phase, false)]).unwrap_or_default(),
    }
}

/// Points along `segs` for the one smooth curve that stands in for them where their own joints
/// cannot be mitred: every joint, and in between every 8 mm at most 12 to a segment. The segments
/// are at most the kernel's 1000 to a path, and each point past [`MAX_FIT_POINTS`] is left out.
fn smooth_fit_points(segs: &[kernel::PathSeg]) -> Vec<Vec3> {
    let lengths: Vec<f64> = segs.iter().map(|seg| seg.length().unwrap_or(0.0)).collect();
    let step = (lengths.iter().sum::<f64>() / MAX_FIT_POINTS as f64).max(8.0);
    let mut pts: Vec<Vec3> = segs.first().map(kernel::PathSeg::start).into_iter().collect();
    for (seg, len) in segs.iter().zip(lengths) {
        if len <= 1e-3 {
            continue;
        }
        let sub = ((len / step).ceil() as usize).clamp(1, 12);
        pts.extend((1..=sub).map(|k| seg.point_on(k as f64 / sub as f64).unwrap_or_else(|| seg.end())));
    }
    let every = pts.len().div_ceil(MAX_FIT_POINTS).max(1);
    let last = pts.len().saturating_sub(1);
    pts.into_iter().enumerate().filter(|(i, _)| i % every == 0 || *i == last).map(|(_, p)| p).collect()
}

/// The most points [`smooth_fit_points`] gives: a curve through them has a span between each two,
/// and the kernel sweeps along 1000 segments at most.
const MAX_FIT_POINTS: usize = 900;

/// Sweep a round or annular profile for a multi-conductor wire or sheath along `segs`, checked
/// with [`kernel::check_kept`] at `rigor`. The profile is two arcs first, as a pipe's is; where
/// that sweep fails or its body does not check, the same circle in 8 arcs, those turned half an
/// arc, and last a sweep along one smooth curve through the path's points are tried.
///
/// # Errors
///
/// Where none of them makes a sound body: what was wrong with the first.
fn sweep_bundle_round(
    plane: &Plane,
    r_in: Option<f64>,
    r_out: f64,
    segs: &[kernel::PathSeg],
    rigor: kernel::rigor::Rigor,
) -> Result<(kernel::Body, usize)> {
    use std::f64::consts::FRAC_PI_8;
    let opts = kernel::SweepOptions::default();
    let sweep = |piece: kernel::PointPiece, n: u32, phase: f64| -> Result<(kernel::Body, usize)> {
        let region = round_region_narcs(r_in, r_out, n, phase);
        let body = kernel::sweep_point_path_with(plane, &region, &kernel::PointPath { pieces: vec![piece] }, &opts)?;
        kernel::with_rigor(rigor, || kernel::check_kept(&body))?;
        Ok((body, region.outer.segs.len()))
    };
    let spans = || kernel::PointPiece::Spans(segs.to_vec());
    let first = match sweep(spans(), 2, 0.0) {
        Ok(made) => return Ok(made),
        Err(e) => e,
    };
    for phase in [0.0, FRAC_PI_8] {
        if let Ok(made) = sweep(spans(), 8, phase) {
            return Ok(made);
        }
    }
    let fit = smooth_fit_points(segs);
    if fit.len() >= 3
        && let Ok(made) = sweep(kernel::PointPiece::Spline { fit, reversed: false }, 8, FRAC_PI_8)
    {
        return Ok(made);
    }
    Err(first)
}

/// Hollow annular tube swept along `segs` (outer radius `r_out`, bore radius `r_in`).
fn swept_annular_body_checked(r_in: f64, r_out: f64, segs: &[kernel::PathSeg], rigor: kernel::rigor::Rigor) -> Result<(kernel::Body, usize)> {
    let first = segs.first().ok_or_else(|| invalid("the sheath has no length"))?;
    let (t, _) = first.tangents().ok_or_else(|| invalid("the sheath spine has no direction"))?;
    let plane = Plane::from_normal(first.start(), t).ok_or_else(|| invalid("the sheath section plane"))?;
    let hole = (r_in > 0.05 && r_in < r_out).then_some(r_in);
    sweep_bundle_round(&plane, hole, r_out, segs, rigor)
}

/// Build a [`PinFan`] for an anchor sitting on a saved connector [`Port`], transforming the port's
/// `exit_dir`, `pin_row_dir`, and `pad_normal` into world space.
fn port_pin_fan(doc: &Document, anchor: &RouteAnchor, pins: &[Option<u32>], max_stub: f64, mat_of: &dyn Fn(&[u64]) -> Option<Mat>) -> Option<PinFan> {
    let AnchorOn::Port(pid) = anchor.on? else { return None };
    let port: &Port = doc.port(pid)?;
    let turn = |d: Vec3| turned_by(mat_of, &port.occurrence, d);
    let exit = turn(port.exit_dir)?;
    let row = port.pin_row_dir.and_then(turn);
    let pad_normal = port.pad_normal.and_then(turn);
    let resolved_pins: Vec<u32> = pins.iter().enumerate().map(|(i, p)| p.unwrap_or((i + 1) as u32)).collect();
    let pincount = port.pin_count.unwrap_or_else(|| u32::try_from(resolved_pins.len().max(1)).unwrap_or(1));
    let layout = if let Some(pitch) = port.pin_pitch_mm.filter(|p| p.is_finite() && *p > 0.0) {
        if pincount >= 6 && port.catalog_id.as_deref().is_some_and(|c| c.contains("minifit") || c.contains("microfit")) {
            PinLayout::TwoRows { pitch_mm: pitch, first_up: true }
        } else {
            PinLayout::Row { pitch_mm: pitch }
        }
    } else if let Some(cat) = &port.catalog_id {
        let meta = ConnectorMeta { connector_type: cat.clone(), pincount, ..ConnectorMeta::default() };
        PinLayout::infer(&meta)
    } else if let Some(net_conn) = doc.route_netlist.connectors.get(&port.name) {
        let meta = ConnectorMeta { connector_type: net_conn.connector_type.clone(), mpn: net_conn.mpn.clone(), pincount, ..ConnectorMeta::default() };
        PinLayout::infer(&meta)
    } else if pincount <= 1 {
        PinLayout::Point
    } else {
        PinLayout::Row { pitch_mm: 2.54 }
    };
    let stub_mm = port.stub_mm().min(max_stub.max(0.0));
    Some(PinFan { exit, row, pad_normal, layout, pincount, pins: resolved_pins, stub_mm, length_mm: None })
}

/// The thinnest wall a sheath's body is given (mm): one of no thickness is no body.
const LEAST_WALL_MM: f64 = 0.01;

/// Sweep the outer sheath sleeves and heat-shrink end cuffs for a laid spine.
fn sweep_sheath_tools(
    sheath: &RouteSheath,
    core_od_mm: f64,
    spans: &[cad_geom::harness_bundle::SheathSpan],
    rigor: kernel::rigor::Rigor,
) -> Result<Vec<Traced>> {
    let wall = sheath.to_covering_spec().effective_wall_mm().max(LEAST_WALL_MM);
    // Clear of the cable inside, by less where the wall is thin.
    let r_in = 0.5 * core_od_mm + (0.25 * wall).min(0.05);
    let sleeve_rgb = sheath.color.as_deref().and_then(color_info).map_or([46, 48, 54], |c| c.rgb);
    let cuff_rgb = [24, 25, 29];
    let mut out = Vec::with_capacity(spans.len());
    for span in spans {
        if span.spans.is_empty() {
            continue;
        }
        let (r_in, r_out, rgb, label) = match span.part {
            SheathPart::Sleeve => (r_in, 0.5 * core_od_mm + wall, sleeve_rgb, "Sheath"),
            SheathPart::Cuff => (r_in, 0.5 * core_od_mm + wall + 0.25, cuff_rgb, "Heat-Shrink Cuff"),
        };
        let (body, seg_count) = swept_annular_body_checked(r_in, r_out, &span.spans, rigor)?;
        let painted = paint_body(body, rgb, Some(label));
        out.push(crate::lineage::pipe_tool(painted, seg_count));
    }
    Ok(out)
}

/// Multi-conductor and/or sheathed `CableBody` evaluation: sweeps individual colour-coded
/// conductors along `lay_bundle` centerlines (honouring port stubs and pin fan-out) plus peelable
/// outer sheath sleeves and cuffs.
fn bundle_tools(
    doc: &Document,
    route: &CableRoute,
    span_conductors: &[RouteSpanConductors],
    corner_radius: Option<f64>,
    warning: &mut Option<String>,
) -> Result<Vec<Traced>> {
    let anchors = effective_anchors(doc, route)?;
    let placed = anchors.iter().enumerate().map(|(i, a)| placed_anchor(doc, route, i, a)).collect::<Result<Vec<_>>>()?;
    let rigor = kernel::rigor::for_design(doc.certify_geometry);
    let uses_spline = doc.route_uses_spline(route, &anchors);
    let mat_of = |occ: &[u64]| doc.placement_frame(occ).ok();
    let branch_tangents = if uses_spline { route_branch_tangents(doc, route, &mat_of) } else { BranchTangents::new() };

    let body_corner = route_body_corner(doc, route, &anchors, span_conductors, corner_radius);
    let path = evaluate_route(doc, route, &anchors, &placed, &branch_tangents, &mat_of, body_corner, Sharp::Refused)?;
    if let Some(said) = smaller_corners_warning(route, corner_radius, &path.smaller_corners) {
        *warning = Some(said);
    }

    // Single-tube route with an outer sheath (no explicit conductors or netlist wires).
    if span_conductors.is_empty() {
        let radius = route
            .od
            .filter(|d| d.is_finite() && *d > 0.0)
            .map(|d| d / 2.0)
            .ok_or_else(|| invalid(format!("cable route `{}` needs conductors or an outside diameter (`od`) for its body", route.name)))?;
        let segs = path.spans;
        let (core_body, core_segs) = if uses_spline {
            swept_wire_body_checked(radius, &segs, rigor)?
        } else {
            (swept_cable_body(radius, &segs)?, Loop2::circle(Vec2::ZERO, radius).segs.len())
        };
        let mut out = vec![crate::lineage::pipe_tool(core_body, core_segs)];
        if let Some(sheath) = &route.sheath {
            let spec = sheath.to_sheath_spec();
            let spine = Spine::new(&segs).map_err(|e| invalid(format!("cable route `{}`: {e}", route.name)))?;
            let spans = sheath_spans(&spine, &spec.layout()).map_err(|e| invalid(format!("cable route `{}` sheath: {e}", route.name)))?;
            out.extend(sweep_sheath_tools(sheath, 2.0 * radius, &spans, rigor)?);
        }
        return Ok(out);
    }

    // Multi-conductor bundle: each branch sub-span is laid on its own along its part of the route,
    // so stepped trunk/branch OD and conductor counts are exact.
    let places = route_split_places(doc, route, &mat_of);
    let mut out = Vec::new();
    for span in span_conductors {
        let laid_bundle = laid_route_span(doc, route, &anchors, &path, span, &places, &mat_of)?;
        for (spec, wire) in span.conductors.iter().zip(&laid_bundle.wires) {
            let r = 0.5 * wire.od_mm;
            let (body, seg_count) = swept_wire_body_checked(r, &wire.spans, rigor)?;
            let (rgb, label) = match color_info(&spec.color) {
                Some(info) => (info.rgb, info.name),
                None => ([40, 44, 52], "Wire"),
            };
            let painted = paint_body(body, rgb, Some(label));
            out.push(crate::lineage::pipe_tool(painted, seg_count));
        }
        if let Some(sheath) = &route.sheath {
            out.extend(sweep_sheath_tools(sheath, laid_bundle.core_od_mm, &laid_bundle.sheath, rigor)?);
        }
    }
    Ok(out)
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

fn swept_wire_body_checked(radius: f64, segs: &[kernel::PathSeg], rigor: kernel::rigor::Rigor) -> Result<(kernel::Body, usize)> {
    let first = segs.first().ok_or_else(|| invalid("the cable has no length"))?;
    let (t, _) = first.tangents().ok_or_else(|| invalid("the cable's first anchors are at one point"))?;
    let plane = Plane::from_normal(first.start(), t).ok_or_else(|| invalid("the cable's section plane"))?;
    sweep_bundle_round(&plane, None, radius, segs, rigor)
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
/// does ([`evaluate_route`]); the ribbon lies flat around each of those unless an anchor there holds its face.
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
    let m = anchor_frame(doc, a)?;
    Some(crate::apply_point(&m, n) - crate::apply_point(&m, Vec3::ZERO))
}

/// Anchor `i` of `route` in the world, where its part is placed in the design: its point and,
/// when it has one, its direction (of any length: the shape takes its unit).
fn placed_anchor(doc: &Document, route: &CableRoute, i: usize, a: &RouteAnchor) -> Result<(Vec3, Option<Vec3>)> {
    let broken = |why: &str| invalid(format!("anchor {} of cable route `{}` {why}", i + 1, route.name));
    if !doc.anchor_holds(a) {
        return Err(broken("is on a port or clip that is not in the design any more; attach it again"));
    }
    let m = part_placed(doc, &a.occurrence, a.component, &a.sources).map_err(broken)?;
    let point = crate::apply_point(&m, a.point);
    let direction = a.direction.map(|d| crate::apply_point(&m, d) - crate::apply_point(&m, Vec3::ZERO));
    Ok((point, direction))
}

/// The world frame of the part at `occurrence` something saved on `component` and `sources` sits
/// on, or why it is not there any more. As the route reader has it: a linked source re-read
/// under the part may have moved the point it was attached to.
pub(super) fn part_placed(
    doc: &Document,
    occurrence: &[u64],
    component: u64,
    sources: &[crate::routes::RouteSource],
) -> std::result::Result<Mat, &'static str> {
    let m = placed_component(doc, occurrence, component).ok_or("is not on its part any more; attach it again")?;
    let now = doc.route_sources(occurrence);
    if now.iter().any(|source| !source.is_known()) || now != sources {
        return Err("is on a linked source that changed or could not be verified: update the link or attach it again");
    }
    Ok(m)
}

/// The world frame of the part anchor `a` sits on ([`placed_component`]).
fn anchor_frame(doc: &Document, a: &RouteAnchor) -> Option<Mat> {
    placed_component(doc, &a.occurrence, a.component)
}

/// The world frame of the part at `occurrence`: its occurrence path walked from the root,
/// where the design places each occurrence (an inactive pattern copy places nothing). `None`
/// when the path no longer leads to `component`.
fn placed_component(doc: &Document, occurrence: &[u64], component: u64) -> Option<Mat> {
    let m = doc.placement_frame(occurrence).ok()?;
    let there = match occurrence.last() {
        Some(id) => doc.occurrences.iter().find(|o| o.id == *id)?.component,
        None => 0,
    };
    (there == component).then_some(m)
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

/// The route's cable solved where `placed` puts its anchors: what the Cable feature sweeps,
/// what `route.accept` saves, and what a route check walks pose by pose. Seeded with the
/// installation the user accepted where the route holds one, so the solve follows the cable
/// the user installed; the errors name the route and its anchors. Solved in `frame`, the
/// first anchor's part ([`part_frame`]), where it is given.
pub fn solved_shape(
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
    shape(&anchors, lengths, seed, ShapeOptions { frame, ..ShapeOptions::default() }).map_err(|e| match e {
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
    })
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
    let solved = solved_shape(route, &anchors, &placed, lengths, None, first_part_frame(doc, &anchors, &placed))?;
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
        return Ok(solved_shape(route, &anchors, &placed, lengths, accepted.as_ref(), frame)?.points());
    }
    if doc.route_uses_spline(route, &anchors) {
        let mat_of = |occ: &[u64]| doc.placement_frame(occ).ok();
        let branch_tangents = route_branch_tangents(doc, route, &mat_of);
        let eval = evaluate_route(doc, route, &anchors, &placed, &branch_tangents, &mat_of, corner_radius, Sharp::Refused)?;
        return Ok(sample_path_spans(&eval.spans, steps.clamp(4, 64)));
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

/// The frame route `route`'s cable is solved in, with its effective anchors placed at `placed`.
fn first_part_frame(doc: &Document, anchors: &[RouteAnchor], placed: &[(Vec3, Option<Vec3>)]) -> Option<Rigid3> {
    let m = anchor_frame(doc, anchors.first()?)?;
    part_frame(&m, placed.first()?.0)
}

/// The most Cable bodies kept to be moved again.
const CABLES_KEPT: usize = 128;

/// Cable bodies lately swept, each with the frame it was solved in, the corners it rounded
/// smaller than the feature's corner radius (each anchor and radius), and the outer loop arc count.
static CABLES: std::sync::Mutex<crate::end_plate::Recent<CableKey, (kernel::Body, Rigid3, Vec<(usize, f64)>, usize)>> =
    std::sync::Mutex::new(crate::end_plate::Recent::new(CABLES_KEPT));

/// How near, in mm (and as a part of a unit direction), an anchor must sit where it sat
/// before, in its first anchor's part, for the cable to be the one before: rounding a
/// placement's turn leaves; far below anything the solve or the sweep resolves.
const SAME_PLACE: f64 = 1e-9;

/// What a cable's body is made from, in the frame of its first anchor's part: the route's own
/// numbers exactly, and its anchors where they sit in that frame. With the kernel's rigor and
/// healing, as the end plates key theirs, and in tests the thread.
struct CableKey {
    /// What a spline cable's body also turns on: how rigorously it is checked.
    checked: Option<kernel::rigor::Rigor>,
    bits: Vec<u64>,
    /// Each anchor's point, and its direction where it has one, in the frame.
    local: Vec<(Vec3, Option<Vec3>)>,
    /// Where the frame is now: not compared, it says where to move the cable to.
    frame: Rigid3,
    rigor: kernel::rigor::Rigor,
    heals: bool,
    #[cfg(test)]
    thread: std::thread::ThreadId,
}

/// What the body of a cable laid as a spline is made from besides its route's own numbers.
struct SplineKey {
    anchors: Vec<SplineAnchor>,
    bend_radius: f64,
    rigor: kernel::rigor::Rigor,
}

impl CableKey {
    fn of(
        route: &CableRoute,
        anchors: &[RouteAnchor],
        radius: f64,
        corner_radius: Option<f64>,
        placed: &[(Vec3, Option<Vec3>)],
        spline: Option<&SplineKey>,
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
        let local = match spline {
            Some(spline) => {
                bits.extend([2, spline.bend_radius.to_bits()]);
                for a in &spline.anchors {
                    bits.extend([a.stub_mm.to_bits(), u64::from(a.auto_flip_tangent), u64::from(a.is_branch)]);
                }
                spline.anchors.iter().map(|a| (back.point(a.point), a.tangent.map(|d| back.vector(d)))).collect()
            }
            None => {
                bits.push(0);
                placed.iter().map(|&(p, d)| (back.point(p), d.map(|d| back.vector(d)))).collect()
            }
        };
        CableKey {
            checked: spline.map(|s| s.rigor),
            bits,
            local,
            frame,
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
        self.checked == other.checked
            && self.bits == other.bits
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
            on: None,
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
            accepted: None,
            wires: Vec::new(),
            lay: None,
            sheath: None,
            is_dynamic: false,
            min_bend_factor: None,
            curve: None,
        };
        let home = Rigid3::IDENTITY;
        let [x, y, _] = cad_geom::frame::frame([0.3, -0.8, 0.5], [0.9, 0.4, 0.1]).unwrap();
        let turn = Rigid3::frame(v(40.0, -7.0, 3.0), Vec3::from(x), Vec3::from(y)).unwrap();
        let placed = |f: Rigid3| local.iter().map(|&(p, d)| (f.point(p), d.map(|d| f.vector(d)))).collect::<Vec<_>>();
        let lengths = [30.0, 20.0];
        let body = |f: Rigid3| {
            swept_cable_body(
                1.5,
                &shape_path(&route, &solved_shape(&route, &route.anchors, &placed(f), &lengths, None, Some(f)).unwrap()).unwrap().spans,
            )
            .unwrap()
        };
        let key = |f: Rigid3, at: &[(Vec3, Option<Vec3>)]| CableKey::of(&route, &route.anchors, 1.5, None, at, None, f);
        assert!(key(home, &placed(home)).matches(&key(turn, &placed(turn))));
        let mut nudged = placed(turn);
        nudged[2].0 += v(0.0, 0.0, 1e-6);
        assert!(!key(home, &placed(home)).matches(&key(turn, &nudged)), "a micron off is another cable");
        let longer = CableRoute { lengths: Some(vec![31.0, 20.0]), ..route.clone() };
        assert!(!key(home, &placed(home)).matches(&CableKey::of(&longer, &longer.anchors, 1.5, None, &placed(turn), None, turn)));
        let moved = moved(&body(home), home, turn).unwrap();
        let (moved, fresh) = (kernel::measure_mass(&moved).unwrap(), kernel::measure_mass(&body(turn)).unwrap());
        assert!((moved.volume - fresh.volume).abs() < 1e-6 * fresh.volume, "{} vs {}", moved.volume, fresh.volume);
        assert!((moved.centroid - fresh.centroid).len() < 1e-6, "{:?} vs {:?}", moved.centroid, fresh.centroid);
    }
}
