//! Finding a way for a bundle between two connectors (`route.auto`), and easing the ways a
//! harness already has (`route.relax`). The geometry is `cad_geom::harness_route`; what is in
//! the way comes from the caller as an [`ObstacleField`].

use std::collections::BTreeMap;

use cad_geom::Aabb3;
use cad_geom::harness_bundle::HarnessError;
use cad_geom::harness_drc::direction_angle;
pub use cad_geom::harness_route::{BoxObstacles, Hold, ObstacleField, RouteEnd, RouteFit, RouteSettings};
use cad_geom::harness_route::{ClipPass, EasedRoute, RelaxRequest, RouteRequest, RouteRole, auto_route, clocked_exit, on_along, relax_routes};
use cad_geom::path::PathSpan;
use cad_values::Vec3;

use crate::bundle::{at_least, required_bend_radius_mm};

/// A clip a bundle goes through.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipGate {
    /// The clip's tag.
    pub tag: String,
    /// The middle of its hole.
    pub point: Vec3,
    /// The direction through it, either way round; `None` for any.
    pub axis: Option<Vec3>,
    /// How far each side of its middle the bundle runs straight (mm).
    pub reach_mm: f64,
}

/// A bundle to find a way for.
#[derive(Clone, Debug, PartialEq)]
pub struct AutoRouteRequest {
    /// Where it starts.
    pub start: RouteEnd,
    /// Where it ends.
    pub end: RouteEnd,
    /// The clips it goes through, in order.
    pub clips: Vec<ClipGate>,
    /// Its outer diameter (mm).
    pub bundle_od_mm: f64,
    /// The gap to keep between it and what is in the way (mm).
    pub clearance_mm: f64,
    /// The bend radius to keep, in outer diameters.
    pub min_bend_factor: f64,
    /// The room it stays in.
    pub room: Aabb3,
    /// Zones it stays out of, besides the obstacles.
    pub keepouts: Vec<Aabb3>,
    /// What ways cost.
    pub settings: RouteSettings,
}

impl AutoRouteRequest {
    /// A bundle 8 mm thick that keeps 3 mm clear and bends by five outer diameters.
    pub fn new(start: RouteEnd, end: RouteEnd, room: Aabb3) -> Self {
        Self {
            start,
            end,
            clips: Vec::new(),
            bundle_od_mm: 8.0,
            clearance_mm: 3.0,
            min_bend_factor: 5.0,
            room,
            keepouts: Vec::new(),
            settings: RouteSettings::default(),
        }
    }
}

/// What a waypoint of a found route is.
#[derive(Clone, Debug, PartialEq)]
pub enum WaypointKind {
    /// The end of the straight at a connector or a clip.
    Straight,
    /// The clip with this tag.
    Clip(String),
    /// A place the route goes by to keep clear.
    Way,
}

/// A place a found route goes by between its ends.
#[derive(Clone, Debug, PartialEq)]
pub struct Waypoint {
    /// Where it is.
    pub point: Vec3,
    /// What it is.
    pub kind: WaypointKind,
    /// The radius the route bends by there (mm), or `None` where it goes straight on.
    pub bend_radius_mm: Option<f64>,
}

/// A way found for a bundle.
#[derive(Clone, Debug, PartialEq)]
pub struct AutoRouteResult {
    /// The places it goes by, without its ends.
    pub waypoints: Vec<Waypoint>,
    /// Its centreline with the corners rounded.
    pub spans: Vec<PathSpan>,
    /// The length of that (mm).
    pub length_mm: f64,
    /// Its least bend radius (mm); infinite for a straight one.
    pub least_bend_radius_mm: f64,
    /// The bend radius it was to keep (mm).
    pub required_bend_radius_mm: f64,
    /// How near its surface comes to what is in the way (mm), no more than the clearance asked.
    pub clearance_mm: f64,
    /// The part of it that runs beside a surface, 0…1.
    pub wall_hugged_fraction: f64,
    /// The step of the grid it was found on (mm).
    pub grid_step_mm: f64,
    /// How many places of that were looked at.
    pub expanded_nodes: usize,
}

impl AutoRouteResult {
    /// Whether it bends no tighter than it should. It keeps its clearance in any case.
    pub fn bends_ok(&self) -> bool {
        at_least(self.least_bend_radius_mm, self.required_bend_radius_mm)
    }
}

/// Finds a clear way for a bundle.
///
/// # Errors
///
/// A request that is not usable, or no clear way.
pub fn find_route<F: ObstacleField + ?Sized>(request: &AutoRouteRequest, field: &mut F) -> Result<AutoRouteResult, HarnessError> {
    let clips: Vec<ClipPass> = request.clips.iter().map(|c| ClipPass { point: c.point, axis: c.axis, reach: c.reach_mm }).collect();
    let required = required_bend_radius_mm(request.bundle_od_mm, None, request.min_bend_factor, None);
    let found = auto_route(
        &RouteRequest {
            start: request.start,
            end: request.end,
            clips: &clips,
            radius: 0.5 * request.bundle_od_mm,
            clearance: request.clearance_mm,
            bend_radius: required,
            room: request.room,
            keepouts: &request.keepouts,
            settings: &request.settings,
        },
        field,
    )?;
    let waypoints = found.anchors.iter().filter_map(|anchor| {
        let kind = match anchor.role {
            RouteRole::Start | RouteRole::End => return None,
            RouteRole::Straight => WaypointKind::Straight,
            RouteRole::Clip(i) => WaypointKind::Clip(request.clips.get(i)?.tag.clone()),
            RouteRole::Way => WaypointKind::Way,
        };
        Some(Waypoint { point: anchor.point, kind, bend_radius_mm: anchor.bend_radius })
    });
    Ok(AutoRouteResult {
        waypoints: waypoints.collect(),
        spans: found.spans,
        length_mm: found.length,
        least_bend_radius_mm: found.fit.least_radius,
        required_bend_radius_mm: required,
        clearance_mm: found.fit.clearance,
        wall_hugged_fraction: found.beside_walls,
        grid_step_mm: found.step,
        expanded_nodes: found.expansions,
    })
}

// --- easing --------------------------------------------------------------------------------------

/// How a bundle leaves a connector.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortExit {
    /// The direction, away from the connector.
    pub direction: Vec3,
    /// How far it runs straight that way (mm).
    pub stub_mm: f64,
    /// For a ring lug that may be turned on its stud, the normal of the pad it lies on.
    pub turns_about: Option<Vec3>,
}

/// A connector, junction or clip that segments of a harness meet at.
#[derive(Clone, Debug, PartialEq)]
pub struct RelaxNode {
    /// Its id.
    pub id: String,
    /// Where it is.
    pub position: Vec3,
    /// How it may move: connectors and clips are fixed, junctions free.
    pub hold: Hold,
    /// How bundles leave it, for a connector.
    pub exit: Option<PortExit>,
    /// How far round it nearness to other things does not count (mm).
    pub exempt_mm: f64,
}

/// A segment of a harness.
#[derive(Clone, Debug, PartialEq)]
pub struct RelaxSegment {
    /// Its id.
    pub id: String,
    /// The node it starts at.
    pub from_node: String,
    /// The node it ends at.
    pub to_node: String,
    /// The places it goes by, in order, and how each may move. A free one may be left out.
    pub waypoints: Vec<(Vec3, Hold)>,
    /// Its outer diameter (mm).
    pub bundle_od_mm: f64,
    /// The bend radius it should keep (mm).
    pub bend_radius_mm: f64,
}

/// How far a harness is eased.
#[derive(Clone, Debug, PartialEq)]
pub struct RelaxOptions {
    /// The gap to keep between bundles and what is in the way (mm).
    pub clearance_mm: f64,
    /// The farthest a node or waypoint may move (mm).
    pub max_shift_mm: f64,
    /// The most rounds.
    pub max_iterations: usize,
    /// Whether ring lugs may be turned to face their wires.
    pub clock_lugs: bool,
    /// Zones to stay out of, besides the obstacles.
    pub keepouts: Vec<Aabb3>,
    /// The room to stay in.
    pub room: Option<Aabb3>,
}

impl Default for RelaxOptions {
    fn default() -> Self {
        Self { clearance_mm: 2.0, max_shift_mm: 18.0, max_iterations: 25, clock_lugs: true, keepouts: Vec::new(), room: None }
    }
}

/// A node after easing.
#[derive(Clone, Debug, PartialEq)]
pub struct RelaxedNode {
    /// Its id.
    pub id: String,
    /// Where it is now.
    pub position: Vec3,
    /// Whether it moved.
    pub moved: bool,
    /// How bundles leave it now: a lug may be turned, and a straight longer.
    pub exit: Option<PortExit>,
    /// How far its lug was turned (degrees); 0 where it was not.
    pub turned_deg: f64,
}

/// A segment after easing.
#[derive(Clone, Debug, PartialEq)]
pub struct RelaxedSegment {
    /// Its id.
    pub id: String,
    /// The waypoints it still has: which of those given, and where it is now.
    pub waypoints: Vec<(usize, Vec3)>,
    /// Its centreline with the corners rounded.
    pub spans: Vec<PathSpan>,
    /// How it kept its limits before.
    pub before: RouteFit,
    /// How it keeps them now.
    pub after: RouteFit,
}

/// A harness after easing.
#[derive(Clone, Debug, PartialEq)]
pub struct RelaxResult {
    /// Its nodes, in the order given.
    pub nodes: Vec<RelaxedNode>,
    /// Its segments, in the order given.
    pub segments: Vec<RelaxedSegment>,
}

impl RelaxResult {
    /// The corners that bend tighter than asked, before and after.
    pub fn tight_corners(&self) -> [usize; 2] {
        let sum = |fit: fn(&RelaxedSegment) -> &RouteFit| self.segments.iter().map(|s| fit(s).tight_corners).sum();
        [sum(|s| &s.before), sum(|s| &s.after)]
    }
}

/// A lug is not turned by less than this (degrees).
const LEAST_TURN_DEG: f64 = 5.0;
/// How near a clearance is found (mm): one that is less by no more is kept.
const CLEARANCE_SLACK_MM: f64 = 0.03;
/// Where along a turned lug's wire the way is looked at (mm).
const LUG_REACH_MM: [f64; 2] = [10.0, 20.0];

/// Eases the segments of a harness that bend too tightly or come too near something: junctions
/// and free waypoints move a little or are left out, straights at connectors get longer, and ring
/// lugs turn on their studs to face their wires. A harness with nothing wrong keeps its places.
///
/// # Errors
///
/// A segment between nodes there are not, two nodes of one id, or lengths that are not usable.
pub fn relax_harness<F: ObstacleField + ?Sized>(
    nodes: &[RelaxNode],
    segments: &[RelaxSegment],
    options: &RelaxOptions,
    field: &mut F,
) -> Result<RelaxResult, HarnessError> {
    let refuse = |reason: String| HarnessError::new("ease a harness", reason);
    let mut place = BTreeMap::new();
    for (i, node) in nodes.iter().enumerate() {
        if place.insert(node.id.as_str(), i).is_some() {
            return Err(refuse(format!("two nodes are called {}", node.id)));
        }
    }
    let ends = segments
        .iter()
        .map(|s| {
            let find = |id: &str| place.get(id).copied().ok_or_else(|| refuse(format!("segment {} runs to {id}, which is no node", s.id)));
            Ok([find(&s.from_node)?, find(&s.to_node)?])
        })
        .collect::<Result<Vec<_>, HarnessError>>()?;
    let mut net = Net::new(nodes, segments, &ends);
    let first = net.relax(options, 0, field)?;

    let mut turned = vec![0.0; nodes.len()];
    let mut fits: Vec<RouteFit> = first.fits();
    for (i, node) in nodes.iter().enumerate().filter(|_| options.clock_lugs) {
        let Some((exit, normal)) = node.exit.and_then(|e| Some((e, e.turns_about?))) else { continue };
        let own: Vec<usize> = ends.iter().enumerate().filter(|(_, ends)| ends.contains(&i)).map(|(k, _)| k).collect();
        let was = LugFit::of(&own, &fits, segments);
        if was.keeps(options.clearance_mm) {
            continue;
        }
        let Some(direction) = clocked_exit(normal, &net.beyond(i, node.position)) else { continue };
        let angle = direction_angle(exit.direction, direction).map_or(0.0, f64::to_degrees);
        let radius = own.iter().filter_map(|k| segments.get(*k)).map(|s| 0.5 * s.bundle_od_mm).fold(0.0, f64::max);
        let [near, far] = LUG_REACH_MM.map(|d| on_along(node.position, direction, d));
        if angle <= LEAST_TURN_DEG || !field.segment_clear(near, far, radius + options.clearance_mm) {
            continue;
        }
        let kept = net.exits.get(i).copied().flatten();
        net.turn(i, node.position, PortExit { direction, ..exit });
        let turned_fits = net.relax(options, 0, field)?.fits();
        // The whole of each bundle that leaves it, not only where it starts, is to stay clear.
        let nearer = own
            .iter()
            .filter_map(|k| fits.get(*k).zip(turned_fits.get(*k)))
            .any(|(was, now)| now.clearance < was.clearance - 1e-6 && now.clearance < options.clearance_mm - CLEARANCE_SLACK_MM);
        if nearer || !LugFit::of(&own, &turned_fits, segments).better(was) {
            if let Some(kept) = kept {
                net.turn(i, node.position, kept);
            }
            continue;
        }
        fits = turned_fits;
        if let Some(turned) = turned.get_mut(i) {
            *turned = angle;
        }
    }

    let eased = net.relax(options, options.max_iterations, field)?;
    let at = |anchor: usize, was: Vec3| eased.0.anchors.get(anchor).copied().unwrap_or(was);
    Ok(RelaxResult {
        nodes: nodes
            .iter()
            .enumerate()
            .map(|(i, node)| {
                let position = at(i, node.position);
                let stub = net.stubs.get(i).copied().flatten();
                let exit = net.exits.get(i).copied().flatten().map(|exit| match stub {
                    Some(stub) => {
                        PortExit { stub_mm: PathSpan::Line { a: position, b: at(stub, position) }.length().unwrap_or(exit.stub_mm), ..exit }
                    }
                    None => exit,
                });
                RelaxedNode {
                    id: node.id.clone(),
                    position,
                    moved: position != node.position,
                    exit,
                    turned_deg: turned.get(i).copied().unwrap_or(0.0),
                }
            })
            .collect(),
        segments: segments
            .iter()
            .zip(&net.first_waypoint)
            .zip(first.0.routes)
            .zip(&eased.0.routes)
            .map(|(((segment, first), was), now)| RelaxedSegment {
                id: segment.id.clone(),
                waypoints: now
                    .anchors
                    .iter()
                    .filter_map(|a| Some((a.checked_sub(*first).filter(|k| *k < segment.waypoints.len())?, eased.0.anchors.get(*a).copied()?)))
                    .collect(),
                spans: now.spans.clone(),
                before: was.after,
                after: now.after,
            })
            .collect(),
    })
}

/// The harness as anchors: the nodes, then the ends of their straights, then the waypoints.
struct Net {
    anchors: Vec<Vec3>,
    holds: Vec<Hold>,
    routes: Vec<EasedRoute>,
    exempt: Vec<(Vec3, f64)>,
    exits: Vec<Option<PortExit>>,
    /// The anchor at the end of each node's straight.
    stubs: Vec<Option<usize>>,
    /// The first anchor of each segment's waypoints.
    first_waypoint: Vec<usize>,
}

struct Eased(cad_geom::harness_route::Relaxed);

impl Eased {
    /// How each segment keeps its limits.
    fn fits(&self) -> Vec<RouteFit> {
        self.0.routes.iter().map(|r| r.after).collect()
    }
}

/// How the segments at a lug keep their limits.
#[derive(Clone, Copy)]
struct LugFit {
    /// The corners too tight.
    tight: usize,
    /// The least part of its bend radius one has.
    bend: f64,
    /// The least clearance of one (mm).
    clearance: f64,
}

impl LugFit {
    fn of(own: &[usize], fits: &[RouteFit], segments: &[RelaxSegment]) -> Self {
        let mut out = Self { tight: 0, bend: 1.0, clearance: f64::INFINITY };
        for (fit, segment) in own.iter().filter_map(|k| fits.get(*k).zip(segments.get(*k))) {
            out.tight += fit.tight_corners;
            out.bend = out.bend.min(fit.least_radius / segment.bend_radius_mm);
            out.clearance = out.clearance.min(fit.clearance);
        }
        out
    }

    /// Whether nothing is wrong, so there is no reason to turn the lug.
    fn keeps(self, clearance_mm: f64) -> bool {
        self.tight == 0 && self.clearance >= clearance_mm - CLEARANCE_SLACK_MM
    }

    /// Whether it is an improvement: the corners first, then how tight they are, then the room.
    fn better(self, than: Self) -> bool {
        let same_bend = (self.bend - than.bend).abs() <= 1e-9;
        self.tight < than.tight
            || (self.tight == than.tight && (self.bend > than.bend + 1e-9 || (same_bend && self.clearance > than.clearance + CLEARANCE_SLACK_MM)))
    }
}

impl Net {
    fn new(nodes: &[RelaxNode], segments: &[RelaxSegment], ends: &[[usize; 2]]) -> Self {
        let mut net = Self {
            anchors: nodes.iter().map(|n| n.position).collect(),
            holds: nodes.iter().map(|n| n.hold).collect(),
            routes: Vec::new(),
            exempt: nodes.iter().filter(|n| n.exempt_mm > 0.0).map(|n| (n.position, n.exempt_mm)).collect(),
            exits: nodes.iter().map(|n| n.exit).collect(),
            stubs: vec![None; nodes.len()],
            first_waypoint: Vec::new(),
        };
        for (node, stub) in nodes.iter().zip(&mut net.stubs) {
            if let Some(exit) = node.exit.filter(|e| e.stub_mm > 0.0) {
                *stub = Some(net.anchors.len());
                net.anchors.push(on_along(node.position, exit.direction, exit.stub_mm));
                net.holds.push(Hold::Along(exit.direction));
            }
        }
        let stub = |of: usize| net.stubs.get(of).copied().flatten();
        for (segment, [from, to]) in segments.iter().zip(ends) {
            let first = net.anchors.len();
            net.first_waypoint.push(first);
            net.anchors.extend(segment.waypoints.iter().map(|(p, _)| *p));
            net.holds.extend(segment.waypoints.iter().map(|(_, h)| *h));
            let anchors =
                [Some(*from), stub(*from)].into_iter().chain((first..net.anchors.len()).map(Some)).chain([stub(*to), Some(*to)]).flatten().collect();
            net.routes.push(EasedRoute { anchors, radius: 0.5 * segment.bundle_od_mm, bend_radius: segment.bend_radius_mm });
        }
        net
    }

    fn relax<F: ObstacleField + ?Sized>(&self, options: &RelaxOptions, rounds: usize, field: &mut F) -> Result<Eased, HarnessError> {
        relax_routes(
            &RelaxRequest {
                anchors: &self.anchors,
                holds: &self.holds,
                routes: &self.routes,
                clearance: options.clearance_mm,
                keepouts: &options.keepouts,
                room: options.room,
                exempt: &self.exempt,
                max_shift: options.max_shift_mm,
                rounds,
            },
            field,
        )
        .map(Eased)
    }

    /// The directions from a node to where its segments go on after their straights.
    fn beyond(&self, node: usize, from: Vec3) -> Vec<Vec3> {
        let stub = self.stubs.get(node).copied().flatten();
        let next = |mut route: Box<dyn Iterator<Item = &usize> + '_>| {
            (route.next() == Some(&node)).then(|| route.find(|a| Some(**a) != stub)).flatten().and_then(|a| self.anchors.get(*a))
        };
        self.routes
            .iter()
            .flat_map(|r| [next(Box::new(r.anchors.iter())), next(Box::new(r.anchors.iter().rev()))])
            .flatten()
            .map(|p| *p - from)
            .collect()
    }

    fn turn(&mut self, node: usize, position: Vec3, exit: PortExit) {
        if let Some(kept) = self.exits.get_mut(node) {
            *kept = Some(exit);
        }
        if let Some(stub) = self.stubs.get(node).copied().flatten() {
            if let Some(anchor) = self.anchors.get_mut(stub) {
                *anchor = on_along(position, exit.direction, exit.stub_mm);
            }
            if let Some(hold) = self.holds.get_mut(stub) {
                *hold = Hold::Along(exit.direction);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn room() -> Aabb3 {
        Aabb3 { min: v(-200.0, -200.0, 0.0), max: v(200.0, 200.0, 200.0) }
    }

    fn end(point: Vec3, exit: Option<Vec3>) -> RouteEnd {
        RouteEnd { point, exit, stub: if exit.is_some() { 12.0 } else { 0.0 } }
    }

    #[test]
    fn a_bundle_goes_round_what_is_in_the_way_and_through_its_clips() {
        let mut battery = BoxObstacles { boxes: vec![Aabb3 { min: v(-30.0, -30.0, 0.0), max: v(30.0, 30.0, 80.0) }] };
        let mut request = AutoRouteRequest::new(end(v(-150.0, 0.0, 14.0), Some(Vec3::X)), end(v(150.0, 0.0, 14.0), Some(Vec3::X * -1.0)), room());
        request.clips = vec![ClipGate { tag: "C1".into(), point: v(0.0, 60.0, 14.0), axis: Some(Vec3::X), reach_mm: 6.0 }];
        let found = find_route(&request, &mut battery).unwrap();
        assert!(found.bends_ok(), "{found:?}");
        assert!(found.clearance_mm > 2.97 && found.length_mm > 300.0);
        assert!(found.waypoints.iter().any(|w| w.kind == WaypointKind::Clip("C1".into()) && w.point == v(0.0, 60.0, 14.0)));

        request.keepouts = vec![Aabb3 { min: v(60.0, -200.0, 0.0), max: v(80.0, 200.0, 200.0) }];
        assert!(find_route(&request, &mut battery).is_err());
    }

    fn port(id: &str, position: Vec3, direction: Vec3, turns_about: Option<Vec3>) -> RelaxNode {
        let exit = Some(PortExit { direction, stub_mm: 10.0, turns_about });
        RelaxNode { id: id.into(), position, hold: Hold::Fixed, exit, exempt_mm: 12.0 }
    }

    fn segment(from: &str, to: &str, waypoints: Vec<(Vec3, Hold)>) -> RelaxSegment {
        RelaxSegment { id: format!("{from}-{to}"), from_node: from.into(), to_node: to.into(), waypoints, bundle_od_mm: 6.0, bend_radius_mm: 20.0 }
    }

    #[test]
    fn a_lug_turns_to_face_its_wire() {
        let nodes = [port("LUG", Vec3::ZERO, Vec3::Y, Some(Vec3::Z)), port("J", v(150.0, 0.0, 0.0), Vec3::X * -1.0, None)];
        let segments = [segment("LUG", "J", Vec::new())];
        let run = |options: &RelaxOptions, field: &mut BoxObstacles| relax_harness(&nodes, &segments, options, field).unwrap();
        let out = run(&RelaxOptions::default(), &mut BoxObstacles::default());
        assert!((out.nodes[0].turned_deg - 90.0).abs() < 1e-9);
        assert_eq!(out.nodes[0].exit.unwrap().direction, Vec3::X);
        assert_eq!(out.tight_corners()[1], 0);
        assert!(out.segments[0].before.tight_corners > 0);

        // Not where the bundle would go through something further on.
        let mut post = BoxObstacles { boxes: vec![Aabb3 { min: v(35.0, -1.0, -10.0), max: v(40.0, 1.0, 10.0) }] };
        let turn_only = RelaxOptions { max_iterations: 0, ..RelaxOptions::default() };
        assert_eq!(run(&turn_only, &mut post).nodes[0].turned_deg, 0.0);
        let kept_out = RelaxOptions { keepouts: post.boxes, ..turn_only };
        assert_eq!(run(&kept_out, &mut BoxObstacles::default()).nodes[0].turned_deg, 0.0);

        // Nor into a wall, nor where that is not asked for.
        let mut wall = BoxObstacles { boxes: vec![Aabb3 { min: v(14.0, -20.0, -20.0), max: v(16.0, 20.0, 20.0) }] };
        assert_eq!(run(&RelaxOptions::default(), &mut wall).nodes[0].turned_deg, 0.0);
        let still = RelaxOptions { clock_lugs: false, ..RelaxOptions::default() };
        assert_eq!(run(&still, &mut BoxObstacles::default()).nodes[0].exit.unwrap().direction, Vec3::Y);
    }

    #[test]
    fn a_lug_whose_wire_is_right_stays() {
        let mut nodes = [port("LUG", Vec3::ZERO, Vec3::Y, Some(Vec3::Z)), port("J", v(1000.0, 0.0, 0.0), Vec3::X * -1.0, None)];
        for node in &mut nodes {
            node.exit.as_mut().unwrap().stub_mm = 100.0;
        }
        let out = relax_harness(&nodes, &[segment("LUG", "J", Vec::new())], &RelaxOptions::default(), &mut BoxObstacles::default()).unwrap();
        assert_eq!(out.segments[0].before.tight_corners, 0);
        assert_eq!((out.nodes[0].turned_deg, out.nodes[0].exit), (0.0, nodes[0].exit));
    }

    #[test]
    fn a_kink_is_eased_and_a_good_route_left_alone() {
        let nodes = [port("A", Vec3::ZERO, Vec3::X, None), port("B", v(200.0, 0.0, 0.0), Vec3::X * -1.0, None)];
        let kink = vec![(v(90.0, 0.0, 0.0), Hold::Free), (v(100.0, 14.0, 0.0), Hold::Free), (v(110.0, 0.0, 0.0), Hold::Free)];
        let out = relax_harness(&nodes, &[segment("A", "B", kink)], &RelaxOptions::default(), &mut BoxObstacles::default()).unwrap();
        let [before, after] = out.tight_corners();
        assert!(before > 0 && after == 0, "{out:?}");
        assert!(out.segments[0].waypoints.iter().all(|(i, _)| *i < 3));

        let good = segment("A", "B", vec![(v(100.0, 10.0, 0.0), Hold::Free)]);
        let out = relax_harness(&nodes, &[good], &RelaxOptions::default(), &mut BoxObstacles::default()).unwrap();
        assert_eq!(out.segments[0].waypoints, [(0, v(100.0, 10.0, 0.0))]);
        assert_eq!(out.nodes[0].exit, nodes[0].exit);
        assert!(relax_harness(&nodes, &[segment("A", "C", Vec::new())], &RelaxOptions::default(), &mut BoxObstacles::default()).is_err());
    }
}
