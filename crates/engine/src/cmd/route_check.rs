//! `route.check`: a cable, hose or wire route in the current pose or over a motion (the design is
//! not changed). The route is its anchors, points on parts as Motion Trace's; the motion is
//! walked once, as a trace walks it, and every anchor is read at each pose: the length between
//! the anchors at every pose (the cut length a cable must cover, and the swing, which is what
//! every cycle flexes it by), the turn at each anchor the route bends through, with the bend's
//! arc length and reach at the radius the anchor allows, the slack loop a fixed cut length
//! leaves, and the tube around the route's clearance to chosen parts (part of #24253). The
//! corners marked `round` are judged instead of passed through: whether their tangent arcs
//! fit on the spans at each pose, and the centreline length with them rounded (part of #3719).

use std::collections::HashMap;

use cad_geom::det::DetMath;
use cad_geom::lean_geom::GuideProfile;
use cad_geom::vec_geom::moved_distance;
use serde_json::{Value, json};
use solidcraft_doc::routes::{CableRoute, RouteAnchor, RouteSection};
use solidcraft_feature_route::shape::{
    Hold, Rigid3, SWEEP_ARC_TURN, Shape, ShapeAnchor, ShapeError, ShapeOptions, Support, Wall, WallContact, WallError, shape, shape_along_guide,
    shape_with_wall,
};
use solidcraft_feature_route::{
    LaidError, RibbonLaidError, RoundedOutcome, RoundedSample, Unresolved, Unrounded, measure, rounded, tube, tube_chord_error,
};
use solidcraft_geom::mesh_distance::TriangleSet;

use crate::params::bad;
use crate::schema::motion_play::{ContactStop, LoopStop};
use crate::schema::route_check::{
    MAX_ANCHORS, MOTION_KEYS, RouteAnchorParam, RouteBend, RouteBranchCheck, RouteCheckParams, RouteChecked, RouteClearance, RouteDisplacement,
    RouteHarnessSegment, RouteHarnessSummary, RouteJointValues, RouteLength, RouteOverlap, RoutePose, RouteRibbon, RouteRibbonBend, RouteRibbonTwist,
    RouteRibbonUnlaid, RouteRounded, RouteRoundedSample, RouteSelfContact, RouteShape, RouteShapeSample, RouteSlackLoop, RouteSolvedInterference,
    RouteSolvedSample, RouteSolvedVerdict, RouteTurn, RouteUnresolved, RouteUnrounded, RouteWallSample,
};
use crate::{Result, Session, Vec3};

pub(crate) const DOC: &str = "route: a saved route, by id or name — or anchors: [{occurrence: id|name or occurrence path, point: [x,y,z] world point on it, radius?: mm, round?: true: the \
     cable may round past this corner at its radius, instead of passing through it (only a corner between two spans, and it needs a radius: the \
     anchor's own or the call's)}…] (2…64, in order along the route; {port: id|name} or {clip: id|name} in place of `occurrence` and `point` puts one on a saved connector port or routing clip, as `route.create` takes it) — one of the two, not both; radius?: the bend radius every anchor \
     without its own allows (mm, above 0); saved rounded corners keep their own radii; od?: the cable's outside diameter (mm, above 0): \
     it sizes the fold check of the turns and the rounded corners (a radius under half of it folds the cable), and with \
     against: [parts] the tube around the route is checked against, or solved_against: [parts] the solved cable's body is \
     checked for overlap. A saved route's own diameter stands in \
     when `od` is left out (the parts the anchors sit \
     on usually stay out: the cable passes through their glands); against: [parts] the tube around the anchor polyline is checked \
     against (a sampled surface gap, not a collision certificate); solved_against: [parts] the body the route's lengths solve at \
     each reached pose is checked for overlap against (every body under them, up to 256; needs the lengths; poses not reached, shapes not solved and bodies not built \
     are reported as not checked, never as clear; not with `against` — call twice to compare); wall?: {occurrence: id|name or occurrence path, \
     point: [x,y,z], normal: [x,y,z], radius?: mm} — a plane through `point` with `normal` on the cable's side, \
     or with `radius` a cylinder about the axis `normal` through `point`, with the cable outside it. \
     The wall moves with its part and can push, never pull, at a touch or along a stretch. \
     Needs `lengths` and `od`; the bends, self-contact and `solved_against` all read the leaned shape (shape.wall \
     says what the cable did at each pose: free | contact {at, from, to, bend_mm?} — `at` is the touch \
     itself or halfway along the stretch from `from` to `to`; the ends coincide for a touch; the cable can also \
     touch elsewhere without a reaction — one contact is reported | unsupported {reason} | \
     not_solved); \
     guide?: {occurrence: id|name or occurrence path, point: [x,y,z] on the edge before rounding, \
     along: [x,y,z] pointing over the edge, normal: [x,y,z] out of the support face, radius: mm above 0} — \
     the face, quarter circle and far face move with the part and extend indefinitely along the edge (`along` × `normal`). \
     This check does not change the saved route or its Cable body. Needs `lengths` and `od`. Give `guide` or `wall`, not both. \
     Read `shape.wall` for contact and `shape.samples` for a length deficit or a failed solve; \
     cut_length?: the length the cable is cut to (mm, above 0): the \
     spare length at every pose, and the deepest slack loop a span forms with it; budget_s?: seconds the clearance and overlap checks run for \
     (above 0, at most 86400; past them they stop with what they found); current_pose: true for one sample where the parts are placed, \
     ignoring uncaptured moves and exploded views (omit study, joint, from, to, index and samples). Otherwise give \
     study: id|name, or joint: id|name with from and to (degrees for \
     angles, mm for distances, or expressions) and index? (which value, default 0); samples? (2…500, default the study's steps + 1, \
     or 100) → anchors, samples, lengths_mm (each sample's straight polyline through the anchors, not the cable along its \
     bends), routed_mm (each sample's cable along the path the route lays, bends included: the solved shape with lengths, the \
     rounded centreline with `round` corners, else the polyline; null where the shape does not solve or the arcs do not fit), \
     length {min_mm, max_mm, swing_mm}, worst {sample, length_mm}, shortest {sample, \
     length_mm}, turns [{anchor, max_deg, at_sample, radius_mm?, arc_mm?, bulge_mm?, folds?: true when the anchor's radius is less than half the cable's outside diameter (the call's `od` or the saved route's own), so the cable cannot bend there without folding its inner side}], stopped_at, stopped_by_loop, \
     stopped_by_contact, excess_mm?, slack_loop? {span, at_sample, depth_mm}?, rounded? {corners: [the anchors marked `round`], \
     samples: [{result: fits, sample, length_mm: the centreline with the corners rounded, at their radii} | {result: folds, sample, corner, radius_mm, min_radius_mm: the arcs fit but this corner's radius is under half the cable's outside diameter (min_radius_mm), so the cable would fold there} | {result: short_span, sample, span, \
     deficit_mm} | {result: unrounded_corner, sample, corner, reason: fold_back|coincident} | {result: unresolved_span, sample, span, within_mm: \
     the span's straight is within this of what the arcs need} | {result: unresolved_corner, sample, corner, reason: reversal|coincident}] (each pose the motion \
     reached; an arc takes its straight off each span it joins, and a span between two rounded corners holds both), length? {min_mm, max_mm, \
     swing_mm} (only when every reached pose fits)}, clearance? {min_mm, at_sample, part, at, \
     stopped_at?} (sampled surface gap only, not a collision certificate), shape? (with lengths: the call's `lengths` for \
     `anchors` — one a span in mm, with each anchor's direction? and slides? as `route.create` takes them — or a saved route's own: \
     the curve of least bending through the anchors that holds the lengths, solved at every pose from the one before) \
     {samples: [{result: solved, sample, tightest_mm} | {result: too_short, sample, first, last, deficit_mm} | {result: unsettled, \
     sample, residual_mm} | {result: straightened, sample, span, anchor} | {result: wall_refused, sample, reason}], \
     tightest: {sample, span, radius_mm, at} or null, poses_below_radius? (with `radius`), self_contact? (with an \
     od: {sample, distance_mm, at} or null)}, solved_interference? (with `solved_against`) {samples: [{sample, requested: [{joint, \
     values}], reached: [{joint, values}], unbuilt?: why no cable body stands at the pose, parts: [{part, body, result: overlap|no_overlap|\
     uncertain|unchecked, reason?, volume_mm3?}]}] (every pose the motion reached; past `stopped_at` none were visited), decided, \
     undecided}, ports_and_clips? [{anchor, port? | clip?: {id, name}, takes_od_mm?, too_thick_mm?: how much thicker the cable is than the clip's bore or a one-pin port's wire}] (the anchors on a saved port or clip), ribbon? (a saved route with a ribbon `section`, laid along its anchors) {width_mm, thickness_mm, bends: [{anchor, \
     radius_mm, edgewise_deg: how far the face leans from a flat bend (0 over its face, 90 in its own plane), edgewise: over 1°, \
     folds: radius under half the thickness, at_sample}], twists: [{from_anchor, to_anchor, twist_deg, length_mm, deg_per_mm, \
     at_sample}] (between neighbouring anchors that hold the face; each at its fastest pose), edgewise, max_deg_per_mm, unlaid: \
     [{sample, reason}]}, branch? (a saved route that branches from another, or that others branch from) {from? {route, name, \
     anchor}, branches?: [{route, name, anchor}], trunk_prefix_mm? and conductor_mm? (a branch: the cable from the harness's start to \
     the split, and to this route's end, at each sample), conductor_length?, harness? (where others branch from it) \
     {total_segment_mm: this route and every one after it, each length counted once, total_segment_length?, segments: [{route, \
     name, from?, leaf, segment_mm, conductor_mm}]}} (a length is null at a pose where a cable it counts cannot be laid) \
     (the design is not changed)";

/// The sides of the tube's cross-section polygon; its chord comes off every clearance gap.
const TUBE_SIDES: usize = 16;
/// The pose-and-part overlap queries the solved-cable check starts, at least: one a body a
/// pose checks that its exact box does not already clear. Past its budget the pairs left are
/// reported as unchecked, and any overlap already found stands.
const MIN_SOLVED_QUERIES: usize = 512;
/// The queries the budget grows by for each body `solved_against` expands to, so a part that
/// gains small bodies (fasteners, inserts) does not spread a fixed budget thinner: 512 for the
/// 32 bodies the check once stopped at. The body count itself is bounded where the bodies are
/// gathered, as the clearance check's is.
const SOLVED_QUERIES_PER_BODY: usize = 16;
/// Vertices the clearance check places over the whole motion, the tube's and the checked
/// parts', before it stops with what it found: a work budget, as a contact sweep's.
const MAX_PLACED: usize = 500_000_000;

/// A bend radius, in mm: above 0, finite and smaller than 1e7, or the message. `None` stays
/// `None`.
pub(super) fn radius(r: Option<f64>, cmd: &str, what: impl std::fmt::Display) -> Result<Option<f64>> {
    match r {
        None => Ok(None),
        Some(r) if r.is_finite() && r > 0.0 && r < 1e7 => Ok(Some(r)),
        Some(_) => Err(bad(cmd, format!("{what} must be above 0, in mm (smaller than 1e7)"))),
    }
}

/// The bend radius each turn allows and the subset of corners that are actually rounded.
pub(super) struct Bends {
    radii: Vec<Option<f64>>,
    pub(super) corners: Vec<(usize, f64)>,
}

pub(super) fn anchor_count(count: usize, route: Option<&str>, cmd: &str) -> Result<()> {
    if (2..=MAX_ANCHORS).contains(&count) {
        Ok(())
    } else if let Some(name) = route {
        Err(bad(cmd, format!("route `{name}` lists 2…{MAX_ANCHORS} anchors along it")))
    } else {
        Err(bad(cmd, format!("`anchors` lists 2…{MAX_ANCHORS} anchors along the route")))
    }
}

impl Bends {
    pub(super) fn given(anchors: &[RouteAnchorParam], default_radius: Option<f64>, cmd: &str) -> Result<Self> {
        anchor_count(anchors.len(), None, cmd)?;
        super::routes::one_place_each(anchors, cmd)?;
        Self::resolve(anchors.iter().map(|a| (a.radius, a.round)), default_radius, None, cmd)
    }

    pub(super) fn saved(anchors: &[RouteAnchor], default_radius: Option<f64>, name: &str, cmd: &str) -> Result<Self> {
        Self::saved_effective(anchors, default_radius, Some(name), cmd)
    }

    pub(super) fn saved_effective(anchors: &[RouteAnchor], default_radius: Option<f64>, name: Option<&str>, cmd: &str) -> Result<Self> {
        anchor_count(anchors.len(), name, cmd)?;
        Self::resolve(anchors.iter().map(|a| (a.radius, a.round)), default_radius, name, cmd)
    }

    fn resolve(
        anchors: impl ExactSizeIterator<Item = (Option<f64>, bool)>,
        default_radius: Option<f64>,
        route: Option<&str>,
        cmd: &str,
    ) -> Result<Self> {
        let count = anchors.len();
        let prefix = route.map_or_else(String::new, |name| format!("route `{name}` "));
        let mut radii = Vec::with_capacity(count);
        let mut corners = Vec::new();
        for (i, (r, round)) in anchors.enumerate() {
            let own = radius(r, cmd, format_args!("{prefix}anchor {i}'s `radius`"))?;
            let effective = own.or(default_radius);
            if round {
                if i == 0 || i + 1 == count {
                    return Err(bad(cmd, format!("{prefix}anchor {i} is an end of the route: `round` marks a corner between two spans")));
                }
                // Saved rounding must describe the same geometry in a check and in the view.
                // A check's radius can still fill in a turn measurement at an unmarked anchor.
                let r = if route.is_some() { own } else { effective };
                let Some(r) = r else {
                    let fix = if route.is_some() { "give `radius` for the anchor" } else { "give `radius` for the anchor or for the route" };
                    return Err(bad(cmd, format!("{prefix}anchor {i} is marked `round` with no bend radius: {fix}")));
                };
                corners.push((i, r));
            }
            radii.push(effective);
        }
        Ok(Self { radii, corners })
    }
}

/// The clearance check's setup: the tube's size, the parts it is measured against (their
/// tessellations as triangle sets, in their own coordinates), and its budgets.
struct Clearance {
    radius: f64,
    chord: f64,
    bodies: Vec<super::contact_sweep::AgainstBody>,
    sets: Vec<TriangleSet>,
    verts: usize,
    deadline: Option<web_time::Instant>,
}

/// Carry the offset support from its part's frame to a reached pose.
fn placed_support(local: Support, m: &solidcraft_doc::Mat) -> Support {
    let point = |p| solidcraft_doc::apply_point(m, p);
    let vector = |v| super::routes::turned(m, v);
    match local {
        Support::Wall(Wall::Plane { point: p, normal }) => Support::Wall(Wall::Plane { point: point(p), normal: vector(normal) }),
        Support::Wall(Wall::Cylinder { origin, axis, radius }) => Support::Wall(Wall::Cylinder { origin: point(origin), axis: vector(axis), radius }),
        Support::Guide(g) => Support::Guide(GuideProfile { join: point(g.join), along: vector(g.along), centre: point(g.centre), radius: g.radius }),
    }
}

pub(super) fn check(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.check";
    let params: RouteCheckParams = crate::schema::read(cmd, p)?;
    if params.current_pose
        && let Some(key) = MOTION_KEYS.into_iter().find(|key| p.get(*key).is_some())
    {
        return Err(bad(cmd, format!("leave out `{key}` when checking the `current_pose`")));
    }
    let default_radius = radius(params.radius, cmd, "`radius`")?;
    // The route to check: its anchors given here, or a saved route by id or name — not both,
    // and not neither. A saved route's anchors are already resolved to the parts they sit
    // on; ad-hoc ones are resolved below.
    // An ad-hoc anchor on a saved port or clip is `held` where that is.
    let (saved, saved_effective, anchors, held, Bends { radii, corners }) = match (params.anchors, params.route) {
        (Some(anchors), None) => {
            if anchors.iter().any(|anchor| anchor.normal.is_some()) {
                return Err(bad(cmd, "an anchor's `normal` holds a flat cable's face: check a saved route with a ribbon `section`"));
            }
            let bends = Bends::given(&anchors, default_radius, cmd)?;
            let held = super::routes::check_anchors(s, &anchors, cmd)?;
            (None, Vec::new(), anchors, held, bends)
        }
        (None, Some(key)) => {
            let saved = super::routes::saved_route(s, &key, cmd)?;
            let effective = s
                .doc
                .route_effective_anchors(saved)
                .ok_or_else(|| bad(cmd, format!("route `{}` branches from a parent route or anchor that is missing or forms a cycle", saved.name)))?;
            let bends = Bends::saved(&effective, default_radius, &saved.name, cmd)?;
            (Some(saved), effective, Vec::new(), Vec::new(), bends)
        }
        (None, None) => return Err(bad(cmd, "give `anchors`, or a saved `route` by id or name")),
        (Some(_), Some(_)) => return Err(bad(cmd, "give `anchors`, or a saved `route`, not both")),
    };
    // A cable of set lengths: the call's for its anchors, or a saved route's own.
    let lengths: Option<Vec<f64>> = match (&saved, params.lengths) {
        (Some(_), Some(_)) => return Err(bad(cmd, "a saved route holds its own lengths: leave `lengths` out")),
        (Some(route), None) => route.lengths.clone(),
        (None, given) => given,
    };
    let flags: Vec<(bool, bool)> = match saved {
        Some(_) => saved_effective.iter().map(|a| (a.round, a.slides)).collect(),
        None => anchors.iter().zip(&held).map(|(a, held)| (a.round, held.as_ref().map_or(a.slides == Some(true), |h| h.slides))).collect(),
    };
    super::routes::shape_inputs(&flags, lengths.as_deref(), cmd)?;
    if let Some(lengths) = &lengths
        && (lengths.len() + 1 != flags.len() || lengths.iter().any(|l| !l.is_finite() || *l < 0.0 || *l >= 1e7))
    {
        return Err(bad(cmd, "`lengths` lists one length a span, each a number of mm, 0 or more (smaller than 1e7)"));
    }
    let explicit_od = radius(params.od, cmd, "`od`")?;
    let cut_length = radius(params.cut_length, cmd, "`cut_length`")?;
    let budget_s = match params.budget_s {
        None => None,
        Some(v) if v > 0.0 && v <= super::analysis::MAX_BUDGET_S => Some(v),
        Some(_) => return Err(bad(cmd, format!("`budget_s` must be a number of seconds above 0, at most {}", super::analysis::MAX_BUDGET_S))),
    };

    let mut t = s.scratch();
    // Moves only shown (an exploded view or an uncaptured move) are not where the joints solve.
    t.clear_pending_moves();
    let saved_points = |t: &Session, route: &CableRoute, effective: &[RouteAnchor]| {
        effective.iter().enumerate().map(|(i, anchor)| super::routes::saved_anchor_at(t, route, i, anchor, cmd)).collect::<Result<Vec<_>>>()
    };
    if let Some(route) = saved {
        // Verify path and identity before sampling as well as on keyed poses; the first key
        // must not hide a broken anchor in the design the caller selected.
        for (i, anchor) in saved_effective.iter().enumerate() {
            super::routes::saved_anchor_at(&t, route, i, anchor, cmd)?;
        }
    }
    // The clearance checks sweep a round tube or body of `od`: a flat cable's width would go
    // unchecked, and a part it crosses could pass as clear.
    if saved.is_some_and(|route| route.section.is_some())
        && let Some(key) = ["against", "solved_against"].into_iter().find(|key| p.get(*key).is_some())
    {
        return Err(bad(cmd, format!("`{key}` checks a round cable: a flat (ribbon) route's clearance is not checked yet")));
    }

    let model_keys = params.motion.study.is_some()
        && params.motion.joint.is_none()
        && s.doc.assembly.studies.get(super::study_index(s, p, cmd)?).is_some_and(|m| m.has_model_keys());
    // Only `against` asks for clearance, and only `solved_against` for the solved body's
    // overlap. Supplying a diameter alone does not request either check.
    let clearance = match p.get("against") {
        Some(raw) => {
            if p.get("solved_against").is_some() {
                return Err(bad(cmd, "give `against` or `solved_against`, not both: check the sketch tube and the solved cable in two calls"));
            }
            let od = explicit_od.or(saved.and_then(|route| route.od));
            let Some(od) = radius(od, cmd, "`od`")? else {
                return Err(bad(cmd, "give `od` and `against` together: the tube's size, and the parts it is checked against"));
            };
            // A keyed rebuild can change the parts, but these meshes were taken before it runs.
            if model_keys {
                return Err(bad(
                    cmd,
                    "clearance does not follow a study that rebuilds parts: give a study without model keys, or drive a `joint` from `from` to `to`",
                ));
            }
            let ids = super::occurrences(s, &json!({"occurrences": raw}), cmd)?;
            let bodies = super::contact_sweep::against_bodies(s, &ids)?;
            if bodies.is_empty() {
                return Err(bad(cmd, "`against` lists no parts with bodies"));
            }
            let verts = bodies.iter().map(|b| b.mesh.positions.len()).sum();
            let sets = bodies.iter().map(|b| TriangleSet::new(&b.mesh)).collect();
            let radius = od / 2.0;
            let chord = tube_chord_error(radius, TUBE_SIDES);
            let deadline =
                budget_s.and_then(|v| std::time::Duration::try_from_secs_f64(v).ok()).and_then(|d| web_time::Instant::now().checked_add(d));
            Some(Clearance { radius, chord, bodies, sets, verts, deadline })
        }
        // `od` alone sizes the fold check of the turns and rounded corners (#32658).
        None => None,
    };
    // Read the pick in the placed assembly. Keep one offset support in its part's frame.
    let pick = match (&params.wall, &params.guide) {
        (Some(_), Some(_)) => return Err(bad(cmd, "give `guide` or `wall`, not both")),
        (Some(w), None) => Some(("wall", &w.occurrence, &w.point, w.normal, w.radius)),
        (None, Some(g)) => Some(("guide", &g.occurrence, &g.point, g.normal, g.radius)),
        (None, None) => None,
    };
    let support = if let Some((key, occurrence, point, normal, round)) = pick {
        if lengths.is_none() {
            return Err(bad(cmd, format!("a `{key}` needs `lengths` or a saved route that holds them")));
        }
        if model_keys {
            return Err(bad(
                cmd,
                format!("a `{key}` does not follow a study that rebuilds parts: give a study without model keys or drive a `joint`"),
            ));
        }
        let (path, local) = super::traced_point(s, &json!({"occurrence": occurrence, "point": point}), cmd)?;
        let inverse = solidcraft_doc::mat_inverse(&super::path_world(&t, &path, cmd)?)
            .ok_or_else(|| bad(cmd, format!("the {key}'s occurrence placement is not invertible")))?;
        let direction = |field: &str, value: Option<[f64; 3]>| -> Result<Vec3> {
            let vector = value.ok_or_else(|| bad(cmd, format!("a `{key}` needs its `{field}`")))?;
            let unit = solidcraft_feature_route::shape::unit_direction(Vec3::from(vector))
                .ok_or_else(|| bad(cmd, format!("a `{key}`'s `{field}` must be [x, y, z] of some length")))?;
            Ok(super::routes::turned(&inverse, unit))
        };
        let normal = direction("normal", normal)?;
        let od = explicit_od.or(saved.and_then(|route| route.od));
        let Some(od) = radius(od, cmd, "`od`")? else {
            return Err(bad(cmd, format!("a `{key}` needs `od` to hold the centreline a cable radius off the surface")));
        };
        let surface = if let Some(g) = &params.guide {
            let along = direction("along", g.along)?;
            let r = round.ok_or_else(|| bad(cmd, "a `guide` needs its `radius`, the corner's rounding"))?;
            if !r.is_finite() || r <= 0.0 || r > 1e6 {
                return Err(bad(cmd, "a `guide`'s `radius` must be above 0 and at most 1e6 mm"));
            }
            Support::Guide(
                GuideProfile::over_edge(local, along, normal, r, od / 2.0)
                    .ok_or_else(|| bad(cmd, "a `guide`'s `along` must be perpendicular to its `normal`"))?,
            )
        } else if let Some(r) = round {
            if !(0.0..=1e6).contains(&r) {
                return Err(bad(cmd, "a rounded `wall`'s `radius` must be a mm above 0"));
            }
            Support::Wall(Wall::Cylinder { origin: local, axis: normal, radius: r + od / 2.0 })
        } else {
            Support::Wall(Wall::Plane { point: local + normal * (od / 2.0), normal })
        };
        Some((path, surface))
    } else {
        None
    };

    // The solved cable's body, checked for overlap against these parts at every pose the motion
    // reaches. The bodies and their exact boxes are read now, where the design places them; each
    // pose then places them by its own frame.
    let solved_targets = match p.get("solved_against") {
        Some(raw) => {
            let od = explicit_od.or(saved.and_then(|route| route.od));
            let Some(od) = radius(od, cmd, "`od`")? else {
                return Err(bad(cmd, "give `od` and `solved_against` together: the swept body's size, and the parts it is checked against"));
            };
            if lengths.is_none() {
                return Err(bad(
                    cmd,
                    "`solved_against` checks the body the route's `lengths` solve: give `lengths`, or check a saved route that holds them",
                ));
            }
            if model_keys {
                return Err(bad(
                    cmd,
                    "solved_against does not follow a study that rebuilds parts: give a study without model keys, or drive a `joint` from `from` to `to`",
                ));
            }
            let ids = super::occurrences(s, &json!({"occurrences": raw}), cmd)?;
            let bodies = super::contact_sweep::against_bodies(s, &ids)?;
            if bodies.is_empty() {
                return Err(bad(cmd, "`solved_against` lists no parts with bodies"));
            }
            let deadline =
                budget_s.and_then(|v| std::time::Duration::try_from_secs_f64(v).ok()).and_then(|d| web_time::Instant::now().checked_add(d));
            Some((bodies, od, deadline))
        }
        None => None,
    };

    // Every anchor's point, as Motion Trace reads it; the motion is then walked once, as a trace
    // walks it, and every anchor read at each pose. One walk, not one per anchor: 64 anchors
    // over 500 samples solve the joints 500 times, not 32,000, and the samples line up by
    // construction, stopping together where the motion stops short.
    let mut anchored = Vec::with_capacity(anchors.len());
    for (anchor, held) in anchors.iter().zip(&held) {
        if let Some(held) = held {
            anchored.push((held.occurrence.clone(), held.point));
            continue;
        }
        let call = json!({
            "occurrence": anchor.occurrence.clone().unwrap_or(Value::Null),
            "point": anchor.point.clone().unwrap_or(Value::Null),
        });
        anchored.push(super::traced_point(s, &call, cmd)?);
    }
    // Each anchor's path and its direction in the part's own frame, where the shape reads them.
    let directed: Vec<(Vec<u64>, Option<Vec3>)> = match (saved, lengths.is_some()) {
        (_, false) => Vec::new(),
        (Some(_), true) => saved_effective.iter().map(|a| (a.occurrence.clone(), a.direction)).collect(),
        (None, true) => {
            let mut placed = s.scratch();
            placed.clear_pending_moves();
            anchors
                .iter()
                .zip(&held)
                .zip(&anchored)
                .map(|((anchor, held), (path, _))| {
                    if let Some(held) = held {
                        return Ok((path.clone(), held.direction));
                    }
                    let Some(d) = anchor.direction else { return Ok((path.clone(), None)) };
                    let inverse = solidcraft_doc::mat_inverse(&super::path_world(&placed, path, cmd)?)
                        .ok_or_else(|| bad(cmd, "the occurrence's placement is not invertible"))?;
                    let local = super::routes::turned(&inverse, Vec3::new(d[0], d[1], d[2]));
                    let local = solidcraft_feature_route::shape::unit_direction(local)
                        .ok_or_else(|| bad(cmd, "an anchor's `direction` must be [x, y, z] of some length"))?;
                    Ok((path.clone(), Some(local)))
                })
                .collect::<Result<Vec<_>>>()?
        }
    };
    let mut sampled_directions: Vec<Vec<Option<Vec3>>> = Vec::new();
    // A flat cable's face normals at every pose, where its anchors' parts turn them.
    let ribbon = saved.and_then(|route| route.section.map(|section| (route, section)));
    let mut sampled_normals: Vec<Vec<Option<Vec3>>> = Vec::new();
    // The frame each pose solves its cable in: the first anchor's part, as the Cable body is.
    let mut sampled_frames: Vec<Option<Rigid3>> = Vec::new();
    let count = saved.map_or(anchored.len(), |_| saved_effective.len());
    let saved_uses_spline = saved.is_some_and(|r| s.doc.route_uses_spline(r, &saved_effective));
    let adhoc_uses_spline = saved.is_none() && lengths.is_none() && corners.is_empty() && held.iter().any(Option::is_some);
    let adhoc_dirs: Vec<(Vec<u64>, Option<Vec3>)> = if adhoc_uses_spline {
        let mut placed = s.scratch();
        placed.clear_pending_moves();
        anchors
            .iter()
            .zip(&held)
            .zip(&anchored)
            .map(|((anchor, held), (path, _))| {
                if let Some(held) = held {
                    return Ok((path.clone(), held.direction));
                }
                let Some(d) = anchor.direction else { return Ok((path.clone(), None)) };
                let inverse = solidcraft_doc::mat_inverse(&super::path_world(&placed, path, cmd)?)
                    .ok_or_else(|| bad(cmd, "the occurrence's placement is not invertible"))?;
                let local = super::routes::turned(&inverse, Vec3::new(d[0], d[1], d[2]));
                let local = solidcraft_feature_route::shape::unit_direction(local)
                    .ok_or_else(|| bad(cmd, "an anchor's `direction` must be [x, y, z] of some length"))?;
                Ok((path.clone(), Some(local)))
            })
            .collect::<Result<Vec<_>>>()?
    } else {
        Vec::new()
    };
    let mut spline_routed_mm: Vec<Option<f64>> = Vec::new();
    let mut spline_stations: Vec<Option<Vec<f64>>> = Vec::new();
    // The rest of a branched route's harness, sampled in the same walk, so the trunk before it and
    // the branches after it are read at the poses it is.
    let mut harness: Vec<HarnessRoute> = saved.map(|route| HarnessRoute::around(s, route, cmd)).unwrap_or_default();
    let any_harness_spline = saved_uses_spline || harness.iter().any(|o| s.doc.route_uses_spline(o.route, &o.effective));
    let (n, mut motion) = if params.current_pose {
        (1, None)
    } else {
        let (default, given, plan) = super::motion_plan(s, p, cmd)?;
        let n = super::sample_count(p, default.min(super::MAX_TRACE), super::MAX_TRACE, cmd)?;
        (n, Some((given, plan)))
    };
    let mut sampled = Vec::with_capacity(n);
    let mut stop = (None, Value::Null, Value::Null);
    let mut clearance_best: Option<(usize, String, [f64; 3], f64)> = None;
    let mut clearance_work = 0usize;
    let mut clearance_stop: Option<usize> = None;
    // What the solved-cable check reads at each pose the motion reaches: where the pose places
    // every checked part, and what the drive asked for and reached (the joints' own values, in
    // the drive's coordinates — a pose the motion stops short of holds at its stop). Poses past
    // a stop are never visited, so they are absent here as they are from `sampled`.
    let mut solved_frames: Vec<Vec<solidcraft_doc::Mat>> = Vec::new();
    let mut solved_requested: Vec<Vec<(u64, Vec<f64>)>> = Vec::new();
    let mut solved_reached: Vec<Vec<(u64, Vec<f64>)>> = Vec::new();
    let mut supports = Vec::new();
    let drc_route_ids: Vec<u64> = params
        .drc
        .as_ref()
        .map(|drc_p| {
            if drc_p.whole_harness.unwrap_or(true) || saved.is_none() {
                s.doc.cable_routes.iter().map(|r| r.id).collect()
            } else if let Some(r) = saved {
                let mut ids = vec![r.id];
                ids.extend(s.doc.route_ancestors(r).into_iter().map(|(pid, _)| pid));
                ids.extend(s.doc.route_descendants(r.id));
                ids.sort_unstable();
                ids.dedup();
                ids
            } else {
                Vec::new()
            }
        })
        .unwrap_or_default();
    let mut drc_clearance_hits = Vec::new();
    let mut drc_unchecked = Vec::new();
    for k in 0..n {
        // A current-pose check reads the placed parts directly. Even an empty drive
        // would solve the joints again and could move them before the measurement.
        let (want, r) = if let Some((given, plan)) = &mut motion {
            let want = plan(&mut t, k, n)?;
            let (r, _) = super::drive_with_contact(&mut t, &want, given)?;
            (want, r)
        } else {
            (Vec::new(), Value::Null)
        };
        if let Some((targets, _, _)) = &solved_targets {
            solved_requested.push(want.iter().map(|(joint, values)| (*joint, values.clone())).collect());
            let placed = crate::cmd::joints::active_joint_values(&t.doc);
            solved_reached.push(want.iter().map(|(joint, _)| (*joint, placed.get(joint).cloned().unwrap_or_default())).collect());
            // One walk down each occurrence path a pose: the bodies of a part share it, and only
            // their offsets differ.
            let mut walked: HashMap<&[u64], solidcraft_doc::Mat> = HashMap::new();
            let mut frames = Vec::with_capacity(targets.len());
            for b in targets {
                let placed = match walked.get(b.path.as_slice()) {
                    Some(m) => *m,
                    None => {
                        let m = super::contact_sweep::path_frame(&t.doc, &b.path, &solidcraft_doc::IDENTITY)?;
                        walked.insert(b.path.as_slice(), m);
                        m
                    }
                };
                frames.push(solidcraft_doc::mat_mul(&placed, &b.offset));
            }
            solved_frames.push(frames);
        }
        let at = match saved {
            Some(route) if model_keys => saved_points(&t, route, &saved_effective)?,
            Some(_) => saved_effective.iter().map(|a| world_point(&t, &a.occurrence, a.point, cmd)).collect::<Result<Vec<_>>>()?,
            None => anchored.iter().map(|(path, local)| world_point(&t, path, *local, cmd)).collect::<Result<Vec<_>>>()?,
        };
        for other in &mut harness {
            let point = |(i, a): (usize, &RouteAnchor)| match model_keys {
                true => super::routes::saved_anchor_at(&t, other.route, i, a, cmd).ok(),
                false => world_point(&t, &a.occurrence, a.point, cmd).ok(),
            };
            let pose = other.effective.iter().enumerate().map(point).collect();
            other.poses.push(pose);
        }
        if any_harness_spline {
            let mat_of = |occ: &[u64]| super::path_world(&t, occ, cmd).ok();
            let bt = solidcraft_doc::document_branch_tangents(&t.doc, &mat_of);
            if let Some(route) = saved
                && saved_uses_spline
            {
                let placed: Vec<(Vec3, Option<Vec3>)> = saved_effective
                    .iter()
                    .zip(&at)
                    .map(|(a, &p)| (p, a.direction.and_then(|d| mat_of(&a.occurrence).map(|m| super::routes::turned(&m, d)))))
                    .collect();
                let eval = solidcraft_doc::evaluate_route_subspan(
                    &t.doc,
                    route,
                    &saved_effective,
                    0..=saved_effective.len().saturating_sub(1),
                    &placed,
                    &bt,
                    &mat_of,
                    None,
                );
                spline_routed_mm.push(eval.as_ref().ok().map(solidcraft_doc::EvaluatedRoutePath::total_length_mm));
                spline_stations.push(eval.ok().and_then(|e| e.anchor_stations));
            }
            for other in &mut harness {
                if !t.doc.route_uses_spline(other.route, &other.effective) {
                    other.spline_stations.push(None);
                    continue;
                }
                let stations = other.poses.last().and_then(|pose| pose.as_ref()).and_then(|pts| {
                    let placed: Vec<(Vec3, Option<Vec3>)> = other
                        .effective
                        .iter()
                        .zip(pts)
                        .map(|(a, &p)| (p, a.direction.and_then(|d| mat_of(&a.occurrence).map(|m| super::routes::turned(&m, d)))))
                        .collect();
                    solidcraft_doc::evaluate_route_subspan(
                        &t.doc,
                        other.route,
                        &other.effective,
                        0..=other.effective.len().saturating_sub(1),
                        &placed,
                        &bt,
                        &mat_of,
                        None,
                    )
                    .ok()
                    .and_then(|e| e.anchor_stations)
                });
                other.spline_stations.push(stations);
            }
        } else if adhoc_uses_spline {
            let n_a = at.len();
            let mut spline_anchors = Vec::with_capacity(n_a);
            for (i, ((&pt, held_a), (path, local_d))) in at.iter().zip(&held).zip(&adhoc_dirs).enumerate() {
                let tangent = local_d.and_then(|d| super::path_world(&t, path, cmd).ok().map(|m| super::routes::turned(&m, d)));
                let is_end = i == 0 || i + 1 == n_a;
                let (stub_mm, auto_flip_tangent) = match held_a.as_ref().and_then(|h| h.on) {
                    Some(solidcraft_doc::ports::AnchorOn::Port(pid)) => {
                        let s_mm = if is_end { t.doc.port(pid).map_or(0.0, solidcraft_doc::ports::Port::stub_mm) } else { 0.0 };
                        (s_mm, false)
                    }
                    Some(solidcraft_doc::ports::AnchorOn::Clip { id, .. }) => {
                        let w = if is_end { 0.0 } else { t.doc.route_clip(id).map_or(0.0, |c| c.width_mm.max(0.0)) };
                        (w, true)
                    }
                    None => (0.0, false),
                };
                spline_anchors.push(cad_geom::harness_route::SplineAnchor { point: pt, tangent, stub_mm, auto_flip_tangent, is_branch: false });
            }
            spline_routed_mm.push(cad_geom::harness_route::tangent_spline_path_with_stations(&spline_anchors, 0.0).ok().map(|p| p.total_length));
        }
        if let Some((path, local)) = &support {
            supports.push(placed_support(*local, &super::path_world(&t, path, cmd)?));
        }
        if let Some(clearance) = &clearance
            && clearance_stop.is_none()
        {
            // The parts' vertex count stands for each pose's query cost, as a contact sweep's
            // placed vertices stand for its samples; past the budget the check stops.
            clearance_work = clearance_work.saturating_add(at.len() * TUBE_SIDES + clearance.verts);
            if clearance_work > MAX_PLACED || clearance.deadline.is_some_and(|d| web_time::Instant::now() >= d) {
                clearance_stop = Some(k);
            } else {
                let (verts, tris) = tube(&at, clearance.radius, TUBE_SIDES).map_err(|e| bad(cmd, e))?;
                for (body, set) in clearance.bodies.iter().zip(&clearance.sets) {
                    let frame = super::contact_sweep::path_frame(&t.doc, &body.path, &body.offset)?;
                    let Some(inverse) = solidcraft_doc::mat_inverse(&frame) else {
                        return Err(bad(cmd, "a checked part's placement is not invertible"));
                    };
                    let tube_set = TriangleSet::try_from_indexed(&verts, &tris, &[], Some(&inverse)).map_err(|e| bad(cmd, e.to_string()))?;
                    if let Some(hit) = set.closest(&tube_set, f64::INFINITY) {
                        let gap = (hit.distance - clearance.chord - body.chord).max(0.0);
                        if clearance_best.as_ref().is_none_or(|&(_, _, _, best)| gap < best) {
                            let point = solidcraft_doc::apply_point(&frame, hit.a);
                            clearance_best = Some((k, body.name.clone(), [point.x, point.y, point.z], gap));
                        }
                    }
                }
            }
        }
        if !directed.is_empty() {
            let directions = directed
                .iter()
                .map(|(path, d)| d.map(|d| super::path_world(&t, path, cmd).map(|m| super::routes::turned(&m, d))).transpose())
                .collect::<Result<Vec<_>>>()?;
            sampled_directions.push(directions);
            let frame = match (directed.first(), at.first()) {
                (Some((path, _)), Some(&origin)) => solidcraft_doc::part_frame(&super::path_world(&t, path, cmd)?, origin),
                _ => None,
            };
            sampled_frames.push(frame);
        }
        if ribbon.is_some() {
            let normals = saved_effective
                .iter()
                .map(|a| a.normal.map(|n| super::path_world(&t, &a.occurrence, cmd).map(|m| super::routes::turned(&m, n))).transpose())
                .collect::<Result<Vec<_>>>()?;
            sampled_normals.push(normals);
        }
        if let Some(drc_p) = &params.drc
            && drc_p.check_clearance
        {
            if !params.current_pose {
                t.evaluate_in_place();
            }
            let hits =
                super::harness::exact_brep_clearance_hits(&t, &drc_route_ids, drc_p.clearance_mm.unwrap_or(0.0).max(0.0), k, &mut drc_unchecked)?;
            drc_clearance_hits.extend(hits);
        }
        sampled.push(at);
        if r["stopped_by_loop"].is_object() || r["stopped_by_contact"].is_object() {
            stop = (Some(k), r["stopped_by_loop"].clone(), r["stopped_by_contact"].clone());
            break;
        }
    }
    let stopped_at = stop.0;
    let stopped_by_loop: Option<LoopStop> = serde_json::from_value(stop.1).map_err(|e| bad(cmd, e.to_string()))?;
    let stopped_by_contact: Option<ContactStop> = serde_json::from_value(stop.2).map_err(|e| bad(cmd, e.to_string()))?;
    let measured = measure(&sampled, &radii, cut_length).ok_or_else(|| bad(cmd, "the motion took no samples"))?;
    // A bend tighter than half the cable's outside diameter would fold its inner side on itself
    // (#32658): flagged wherever the diameter is known, the call's or the saved route's. A turn
    // whose arc at the anchor's radius is shorter than this is straight: anchors in line give a
    // turn of rounding noise, not a bend (mm).
    const STRAIGHT_ARC_MM: f64 = 1e-6;
    let half_od = explicit_od.or(saved.and_then(|route| route.od)).map(|od| od / 2.0);
    let turns: Vec<RouteTurn> = measured
        .turns
        .into_iter()
        .map(|turn| RouteTurn {
            folds: turn.arc_mm.is_some_and(|arc| arc > STRAIGHT_ARC_MM) && matches!((turn.radius_mm, half_od), (Some(r), Some(half)) if r < half),
            anchor: turn.anchor,
            max_deg: turn.max_deg,
            at_sample: turn.at_sample,
            radius_mm: turn.radius_mm,
            arc_mm: turn.arc_mm,
            bulge_mm: turn.bulge_mm,
        })
        .collect();
    let folding: Vec<usize> = turns.iter().filter(|t| t.folds).map(|t| t.anchor).collect();

    // The shapes the motion's poses solve: the reply's `shape` block, and the same solved shapes
    // for the overlap check, so both speak about one cable a pose.
    // Where the user accepted an installation, the chain follows it: the first pose is seeded
    // from the accepted shape, and the reply says it did. A saved centreline that does not read
    // back says so too, and the chain starts cold.
    let accepted = saved.and_then(|route| route.accepted.as_ref());
    let accepted_seed = accepted.and_then(|accepted| accepted.seed());
    let followed_accepted = accepted.map(|_| accepted_seed.is_some());
    let (shape, solved_at) = match lengths.as_ref() {
        Some(lengths) => {
            let (shape, solved) = shapes(
                &sampled,
                &sampled_directions,
                &sampled_frames,
                &flags,
                lengths,
                default_radius,
                explicit_od.or(saved.and_then(|r| r.od)),
                accepted_seed.as_ref(),
                followed_accepted,
                &supports,
                ShapeOptions::default(),
                cmd,
            )?;
            (Some(shape), Some(solved))
        }
        None => (None, None),
    };
    let rounded_samples =
        (!corners.is_empty()).then(|| rounded(&sampled, &corners).ok_or_else(|| bad(cmd, "the motion took no samples"))).transpose()?;
    // The cable along the path the route lays at each pose: the solved shape with lengths, the
    // rounded centreline with `round` corners, or else the polyline, which is then the path.
    let routed_mm: Vec<Option<f64>> = match (solved_at.as_deref(), rounded_samples.as_deref()) {
        (Some(solved), _) => solved
            .iter()
            .map(|pose| match pose {
                PoseSolved::Leaned { shape, .. } => Some(shape.length_mm()),
                PoseSolved::Failed(_) | PoseSolved::Refused(_) | PoseSolved::GuideTooShort { .. } => None,
            })
            .collect(),
        (None, _) if saved_uses_spline || adhoc_uses_spline => spline_routed_mm,
        (None, Some(samples)) => samples
            .iter()
            .map(|sample| match sample.outcome {
                RoundedOutcome::Fits(length_mm) => Some(length_mm),
                _ => None,
            })
            .collect(),
        (None, None) => measured.lengths_mm.iter().copied().map(Some).collect(),
    };
    let solved_interference = match (&solved_targets, solved_at.as_deref()) {
        (Some((targets, od, deadline)), Some(solved)) => {
            Some(solved_interference(solved, targets, &solved_frames, &solved_requested, &solved_reached, *od, *deadline, cmd)?)
        }
        _ => None,
    };
    let checked_od = explicit_od.or(saved.and_then(|route| s.doc.effective_route_od(route)));
    let max_wire_od =
        saved.and_then(|route| s.doc.route_span_conductors(route).iter().flat_map(|sp| &sp.conductors).map(|c| c.od_mm()).reduce(f64::max));
    let ports_and_clips = match saved {
        Some(_) => super::routes::ports_and_clips(&s.doc, saved_effective.iter().enumerate(), checked_od, max_wire_od),
        None => super::routes::ports_and_clips(&s.doc, held.iter().enumerate().filter_map(|(i, a)| Some((i, a.as_ref()?))), checked_od, None),
    };
    let branch =
        saved.and_then(|route| branch_check_reply(s, route, &saved_effective, &sampled, &corners, &routed_mm, &spline_stations, &harness, cmd));
    let max_delta_l_pct = if routed_mm.len() > 1 {
        routed_mm
            .first()
            .copied()
            .flatten()
            .filter(|&l0| l0 > 1e-6)
            .map(|l0| routed_mm.iter().filter_map(|v| *v).map(|lk| (lk - l0).abs() / l0 * 100.0).fold(0.0_f64, f64::max))
    } else {
        None
    };
    let drc = params
        .drc
        .as_ref()
        .map(|drc_p| {
            let mut nom = s.scratch();
            nom.clear_pending_moves();
            super::harness::evaluate_route_drc(
                &nom,
                saved.map(|r| r.id),
                drc_p,
                sampled.len(),
                max_delta_l_pct,
                drc_clearance_hits,
                drc_unchecked,
                cmd,
            )
        })
        .transpose()?;

    super::typed_reply(
        cmd,
        RouteChecked {
            anchors: count,
            samples: sampled.len(),
            lengths_mm: measured.lengths_mm,
            routed_mm,
            length: RouteLength { min_mm: measured.min_mm, max_mm: measured.max_mm, swing_mm: measured.swing_mm },
            worst: RoutePose { sample: measured.longest_sample, length_mm: measured.max_mm },
            shortest: RoutePose { sample: measured.shortest_sample, length_mm: measured.min_mm },
            turns,
            stopped_at,
            stopped_by_loop,
            stopped_by_contact,
            excess_mm: measured.excess_mm,
            slack_loop: measured.slack_loop.map(|slack| RouteSlackLoop { span: slack.span, at_sample: slack.at_sample, depth_mm: slack.depth_mm }),
            rounded: rounded_samples.map(|samples| rounded_reply(samples, &corners, &folding, half_od)).transpose()?,
            clearance: clearance.is_some().then(|| RouteClearance {
                min_mm: clearance_best.as_ref().map(|&(_, _, _, gap)| gap),
                at_sample: clearance_best.as_ref().map(|&(sample, _, _, _)| sample),
                part: clearance_best.as_ref().map(|(_, part, _, _)| part.clone()),
                at: clearance_best.as_ref().map(|&(_, _, at, _)| at),
                stopped_at: clearance_stop,
            }),
            shape,
            solved_interference,
            ports_and_clips,
            ribbon: ribbon.map(|(_, section)| ribbon_reply(section, &sampled, &sampled_normals, &corners)),
            branch,
            drc,
            param_warnings: Vec::new(),
        },
    )
}

/// Another route of the harness a checked route is in, read at the same poses.
struct HarnessRoute<'a> {
    route: &'a CableRoute,
    effective: Vec<RouteAnchor>,
    /// Its rounded corners; `None`: its anchors or bends cannot be read, so it has no length.
    corners: Option<Vec<(usize, f64)>>,
    /// Its anchors at each pose, or `None` where one is broken.
    poses: Vec<Option<Vec<Vec3>>>,
    /// Cumulative spline arc-length stations at each pose when laid as a spline.
    spline_stations: Vec<Option<Vec<f64>>>,
}

impl<'a> HarnessRoute<'a> {
    /// The routes `route` branches from and those that branch from it, at any depth.
    fn around(s: &'a Session, route: &CableRoute, cmd: &str) -> Vec<Self> {
        let mut ids: Vec<u64> = s.doc.route_ancestors(route).into_iter().map(|(id, _)| id).collect();
        ids.extend(s.doc.route_descendants(route.id));
        let read = |route: &'a CableRoute| {
            let effective = s.doc.route_effective_anchors(route).unwrap_or_default();
            let corners = Bends::saved(&effective, None, &route.name, cmd).ok().map(|bends| bends.corners);
            HarnessRoute { route, effective, corners, poses: Vec::new(), spline_stations: Vec::new() }
        };
        ids.into_iter().filter_map(|id| s.doc.cable_route(id)).map(read).collect()
    }

    /// How much of its cable runs up to its anchor `up_to` at sample `k`, in mm; `None` where it
    /// cannot be laid there, or its set lengths do not reach.
    fn prefix_mm(&self, k: usize, up_to: usize, cmd: &str) -> Option<f64> {
        if let Some(len) = self.spline_stations.get(k).and_then(|s| s.as_ref()).and_then(|s| s.get(up_to).copied()) {
            return Some(len);
        }
        let (corners, pose) = (self.corners.as_ref()?, self.poses.get(k)?.as_ref()?);
        if let Some(lengths) = &self.route.lengths {
            super::routes::reaches(&self.effective, lengths, pose, cmd).ok()?;
        }
        super::routes::laid_prefix(self.route, &self.effective, pose, corners, up_to)
    }
}

/// The range of `values`; `None` where there are none, or one could not be read.
fn length_envelope(values: &[Option<f64>]) -> Option<RouteLength> {
    let read: Vec<f64> = values.iter().copied().collect::<Option<_>>()?;
    let (min, max) = read.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &v| (a.min(v), b.max(v)));
    (!read.is_empty()).then_some(RouteLength { min_mm: min, max_mm: max, swing_mm: max - min })
}

/// The `branch` block of a check of `route` (its `effective` anchors at each of `sampled`, its
/// cable `routed_mm` long there), where it is part of a harness: `None` when it branches from
/// nothing and nothing branches from it. `others`: the rest of the harness.
#[allow(clippy::too_many_arguments)]
fn branch_check_reply(
    s: &Session,
    route: &CableRoute,
    effective: &[RouteAnchor],
    sampled: &[Vec<Vec3>],
    corners: &[(usize, f64)],
    routed_mm: &[Option<f64>],
    spline_stations: &[Option<Vec<f64>>],
    others: &[HarnessRoute],
    cmd: &str,
) -> Option<RouteBranchCheck> {
    let from = super::routes::branch_parent(s, route);
    let branches = super::routes::branch_children(s, route);
    if from.is_none() && branches.is_empty() {
        return None;
    }
    let samples = routed_mm.len();
    let other = |id: u64| others.iter().find(|o| o.route.id == id);
    // A route's cable up to its anchor `split` at sample `k`: the checked route's as it was laid.
    let prefix = |id: u64, split: usize, k: usize| -> Option<f64> {
        if split == 0 {
            return Some(0.0);
        }
        if id != route.id {
            return other(id)?.prefix_mm(k, split, cmd);
        }
        if let Some(len) = spline_stations.get(k).and_then(|s| s.as_ref()).and_then(|s| s.get(split).copied()) {
            return Some(len);
        }
        let whole = routed_mm.get(k).copied().flatten()?;
        if split + 1 == effective.len() {
            return Some(whole);
        }
        super::routes::laid_prefix(route, effective, sampled.get(k)?, corners, split)
    };
    // The cable from the harness's root to where `of` starts, at each sample.
    let trunk = |of: &CableRoute| -> Vec<Option<f64>> {
        let ancestors = s.doc.route_ancestors(of);
        (0..samples).map(|k| ancestors.iter().map(|&(id, split)| prefix(id, split, k)).sum()).collect()
    };
    let conductor =
        |trunk: &[Option<f64>], own: &[Option<f64>]| -> Vec<Option<f64>> { trunk.iter().zip(own).map(|(&t, &o)| Some(t? + o?)).collect() };
    let trunk_prefix = trunk(route);
    let own_conductor = conductor(&trunk_prefix, routed_mm);
    let harness = (!branches.is_empty()).then(|| {
        let mut segments = vec![RouteHarnessSegment {
            route: route.id,
            name: route.name.clone(),
            from: from.clone(),
            leaf: false,
            segment_mm: routed_mm.to_vec(),
            conductor_mm: own_conductor.clone(),
        }];
        for after in s.doc.route_descendants(route.id).into_iter().filter_map(|id| s.doc.cable_route(id)) {
            // One that cannot be read stays listed, with no length, and leaves the total without
            // one: a harness is never reported shorter than it is.
            let whole = |k: usize| other(after.id).and_then(|o| o.prefix_mm(k, o.effective.len().checked_sub(1)?, cmd));
            let segment_mm: Vec<Option<f64>> = (0..samples).map(whole).collect();
            segments.push(RouteHarnessSegment {
                route: after.id,
                name: after.name.clone(),
                from: super::routes::branch_parent(s, after),
                leaf: s.doc.route_branch_children(after.id).is_empty(),
                conductor_mm: conductor(&trunk(after), &segment_mm),
                segment_mm,
            });
        }
        let total_segment_mm: Vec<Option<f64>> =
            (0..samples).map(|k| segments.iter().map(|seg| seg.segment_mm.get(k).copied().flatten()).sum()).collect();
        let total_segment_length = length_envelope(&total_segment_mm);
        RouteHarnessSummary { total_segment_mm, total_segment_length, segments }
    });
    let branched = from.is_some();
    Some(RouteBranchCheck {
        from,
        branches,
        conductor_length: if branched { length_envelope(&own_conductor) } else { None },
        trunk_prefix_mm: branched.then_some(trunk_prefix),
        conductor_mm: branched.then_some(own_conductor),
        harness,
    })
}

/// One pose's solve: the shape (free, or leaning on the wall), why it failed, or why the wall
/// could not be held.
enum PoseSolved {
    Leaned { shape: Shape, contact: Option<WallContact> },
    Failed(ShapeError),
    GuideTooShort { first: usize, last: usize, deficit_mm: f64 },
    Refused(&'static str),
}

fn guide_shortfall(deficit_mm: f64) -> String {
    if deficit_mm < 0.001 {
        "the cable is less than 0.001 mm too short to wrap the guide at this pose".into()
    } else {
        format!("the cable is {deficit_mm:.3} mm too short to wrap the guide at this pose")
    }
}

/// The cable's shape at every sampled pose, each solved from the one before, and what its
/// bends come to over the motion. With a wall, each pose solves leaning on it where the pose
/// leaves the wall's part.
#[allow(clippy::too_many_arguments)]
fn shapes(
    sampled: &[Vec<Vec3>],
    directions: &[Vec<Option<Vec3>>],
    frames: &[Option<Rigid3>],
    flags: &[(bool, bool)],
    lengths: &[f64],
    radius: Option<f64>,
    od: Option<f64>,
    initial: Option<&Shape>,
    followed_accepted: Option<bool>,
    supports: &[Support],
    options: ShapeOptions,
    cmd: &str,
) -> Result<(RouteShape, Vec<PoseSolved>)> {
    let world = |v: Vec3| [v.x, v.y, v.z];
    // The last pose that solved: the next pose is seeded from it, over any that failed between,
    // as the loop follows one cable. The chain starts from the accepted installation where the
    // route holds one.
    let mut seed: Option<Shape> = initial.cloned();
    let mut solved_at = Vec::with_capacity(sampled.len());
    let mut samples = Vec::with_capacity(sampled.len());
    let mut tightest: Option<RouteBend> = None;
    let mut displacement: Option<RouteDisplacement> = None;
    let mut below = 0;
    let mut contact: Option<RouteSelfContact> = None;
    let mut wall_samples = (!supports.is_empty()).then(Vec::new);
    for (sample, (points, dirs)) in sampled.iter().zip(directions).enumerate() {
        let anchors: Vec<ShapeAnchor> = points
            .iter()
            .zip(dirs)
            .zip(flags)
            .map(|((&point, &direction), &(_, slides))| ShapeAnchor { point, hold: if slides { Hold::Sliding } else { Hold::Tied }, direction })
            .collect();
        let options = ShapeOptions { frame: frames.get(sample).copied().flatten(), ..options };
        let support = supports.get(sample);
        let leaned = support.map(|surface| match surface {
            Support::Guide(g) => shape_along_guide(&anchors, lengths, seed.as_ref(), *g, options),
            Support::Wall(w) => shape_with_wall(&anchors, lengths, seed.as_ref(), w, options),
        });
        let solved = match leaned {
            Some(Ok(leaned)) => PoseSolved::Leaned { shape: leaned.shape, contact: leaned.contact },
            Some(Err(WallError::Free(e))) => PoseSolved::Failed(e),
            Some(Err(WallError::GuideTooShort { first, last, deficit_mm })) => PoseSolved::GuideTooShort { first, last, deficit_mm },
            Some(Err(WallError::Unsupported(why))) => PoseSolved::Refused(why),
            Some(Err(WallError::Unsettled { iterations, residual_mm })) => PoseSolved::Failed(ShapeError::Unsettled { iterations, residual_mm }),
            None => match shape(&anchors, lengths, seed.as_ref(), options) {
                Ok(shape) => PoseSolved::Leaned { shape, contact: None },
                Err(e) => PoseSolved::Failed(e),
            },
        };
        match solved {
            PoseSolved::Leaned { shape: solved, contact: touch } => {
                let bend = solved.tightest();
                if let Some(bend) = &bend {
                    if radius.is_some_and(|r| bend.radius_mm < r) {
                        below += 1;
                    }
                    if tightest.as_ref().is_none_or(|t| bend.radius_mm < t.radius_mm) {
                        tightest = Some(RouteBend { sample, span: bend.span, radius_mm: bend.radius_mm, at: world(bend.at) });
                    }
                }
                // The one cable's displacement from where it was accepted: the farthest any
                // point of the accepted shape lies from this pose's shape (the poses' own
                // node counts differ - the resting's assembly among them - so the distance
                // is point-to-polyline, not point-to-point).
                if let Some(accepted) = initial {
                    let moved = moved_distance(
                        &accepted.spans.iter().flat_map(|sp| sp.points.iter()).copied().collect::<Vec<_>>(),
                        &solved.spans.iter().flat_map(|sp| sp.points.iter()).copied().collect::<Vec<_>>(),
                    );
                    if displacement.as_ref().is_none_or(|d| moved > d.max_mm) {
                        displacement = Some(RouteDisplacement { sample, max_mm: moved });
                    }
                }
                if let Some(touch) = od.and_then(|od| solved.closest_contact(od))
                    && contact.as_ref().is_none_or(|c| touch.distance_mm < c.distance_mm)
                {
                    contact = Some(RouteSelfContact { sample, distance_mm: touch.distance_mm, at: world(touch.at) });
                }
                samples.push(RouteShapeSample::Solved { sample, tightest_mm: bend.map(|b| b.radius_mm) });
                if let Some(wall_samples) = &mut wall_samples {
                    wall_samples.push(match touch {
                        Some(touch) => {
                            let at = support.and_then(|s| touch.midpoint_on(&solved, *s));
                            match (touch.endpoints(&solved), at) {
                                (Some((from, to)), Some(at)) => {
                                    let bend_mm = solved.bends().into_iter().filter(|b| touch.includes(b)).map(|b| b.radius_mm).reduce(f64::min);
                                    RouteWallSample::Contact { sample, at: world(at), from: world(from), to: world(to), bend_mm }
                                }
                                _ => RouteWallSample::NotSolved { sample },
                            }
                        }
                        None => RouteWallSample::Free { sample },
                    });
                }
                seed = Some(solved.clone());
                solved_at.push(PoseSolved::Leaned { shape: solved, contact: touch });
            }
            PoseSolved::Failed(e) => {
                let entry = match &e {
                    ShapeError::TooShort { first, last, deficit_mm } => {
                        RouteShapeSample::TooShort { sample, first: *first, last: *last, deficit_mm: *deficit_mm }
                    }
                    ShapeError::Unsettled { residual_mm, .. } => RouteShapeSample::Unsettled { sample, residual_mm: *residual_mm },
                    ShapeError::Straightened { span, anchor } => RouteShapeSample::Straightened { sample, span: *span, anchor: *anchor },
                    ShapeError::Invalid(why) => return Err(bad(cmd, *why)),
                };
                samples.push(entry);
                if let Some(wall_samples) = &mut wall_samples {
                    wall_samples.push(RouteWallSample::NotSolved { sample });
                }
                solved_at.push(PoseSolved::Failed(e));
            }
            PoseSolved::GuideTooShort { first, last, deficit_mm } => {
                samples.push(RouteShapeSample::TooShort { sample, first, last, deficit_mm });
                if let Some(wall_samples) = &mut wall_samples {
                    wall_samples.push(RouteWallSample::Unsupported { sample, reason: guide_shortfall(deficit_mm) });
                }
                solved_at.push(solved);
            }
            PoseSolved::Refused(why) => {
                samples.push(RouteShapeSample::WallRefused { sample, reason: why.into() });
                if let Some(wall_samples) = &mut wall_samples {
                    wall_samples.push(RouteWallSample::Unsupported { sample, reason: why.into() });
                }
                solved_at.push(PoseSolved::Refused(why));
            }
        }
    }
    Ok((
        RouteShape {
            samples,
            tightest,
            poses_below_radius: radius.map(|_| below),
            self_contact: od.map(|_| contact),
            followed_accepted,
            wall: wall_samples,
            displacement,
        },
        solved_at,
    ))
}

#[test]
fn a_capped_wall_solve_reports_no_contact_or_bend() {
    // The free R20 quarter circle bulges 5.86 mm past its chord. Three steps settle
    // that arc, but not the extra bend needed to clear the wall at 5.5 mm.
    let offset = 5.5 / std::f64::consts::SQRT_2;
    let wall = Wall::Plane { point: Vec3::new(offset, 20.0 - offset, 12.0), normal: Vec3::new(-1.0, 1.0, 0.0) };
    let (shape, solved_at) = shapes(
        &[vec![Vec3::new(-10.0, 10.0, 12.0), Vec3::new(10.0, 30.0, 12.0)]],
        &[vec![Some(Vec3::new(1.0, 0.0, 0.0)), Some(Vec3::new(0.0, 1.0, 0.0))]],
        &[None],
        &[(false, false); 2],
        &[10.0 * std::f64::consts::PI],
        None,
        Some(2.0),
        None,
        None,
        &[Support::Wall(wall)],
        ShapeOptions { max_iterations: 3, ..ShapeOptions::default() },
        "route.check",
    )
    .unwrap();
    let reply = serde_json::to_value(shape).unwrap();
    assert_eq!(reply["samples"][0]["result"], "unsettled");
    assert_eq!(reply["wall"][0], json!({"sample": 0, "result": "not_solved"}));
    assert_eq!(reply.get("tightest"), Some(&Value::Null));
    assert!(matches!(solved_at.as_slice(), [PoseSolved::Failed(ShapeError::Unsettled { iterations: 3, .. })]));
}

/// Why no cable body stands at a pose, from the shape that did not solve. The same failure is in
/// `shape.samples`; this stands on its own, for the overlap check's reader.
fn unbuilt_reason(e: &ShapeError) -> String {
    match e {
        ShapeError::TooShort { first, last, deficit_mm } => {
            format!("the cable is {deficit_mm:.1} mm too short to reach from anchor {} to anchor {} at this pose", first + 1, last + 2)
        }
        ShapeError::Straightened { span, anchor } => {
            format!(
                "the cable is pulled straight from anchor {} to anchor {} at this pose, so it cannot leave anchor {} along its direction",
                span + 1,
                span + 2,
                anchor + 1
            )
        }
        ShapeError::Unsettled { .. } => "the cable's shape did not settle at this pose".into(),
        ShapeError::Invalid(why) => (*why).into(),
    }
}

/// The solved cable's body against the parts in `solved_against`, at every pose the motion
/// reached. The shape each pose solved — the same one `shape` reports — is swept into one body,
/// and every part's body is placed where the pose leaves it. Both verdicts need evidence: an
/// overlap is a shared volume above the app's noise floor (as `inspect.interference` takes it)
/// or interiors the kernel proves overlap; a no-overlap is interiors certified apart (pure
/// contact counts) or exact boxes apart. A pair the kernel cannot decide is `uncertain`, a pair
/// the check did not reach `unchecked`; neither is clear, and any overlap already found stands
/// when the budget runs out.
#[allow(clippy::too_many_arguments)]
fn solved_interference(
    solved_at: &[PoseSolved],
    targets: &[super::contact_sweep::AgainstBody],
    frames: &[Vec<solidcraft_doc::Mat>],
    requested: &[Vec<(u64, Vec<f64>)>],
    reached: &[Vec<(u64, Vec<f64>)>],
    od: f64,
    deadline: Option<web_time::Instant>,
    cmd: &str,
) -> Result<RouteSolvedInterference> {
    let apart = |a: &solidcraft_geom::Aabb3, b: &solidcraft_geom::Aabb3| {
        a.max.x < b.min.x || b.max.x < a.min.x || a.max.y < b.min.y || b.max.y < a.min.y || a.max.z < b.min.z || b.max.z < a.min.z
    };
    let mut samples = Vec::with_capacity(solved_at.len());
    let mut decided = 0usize;
    let mut undecided = 0usize;
    let mut queries = 0usize;
    let max_queries = MIN_SOLVED_QUERIES.max(targets.len().saturating_mul(SOLVED_QUERIES_PER_BODY));
    for (sample, solved) in solved_at.iter().enumerate() {
        let as_values = |list: &[Vec<(u64, Vec<f64>)>]| {
            list.get(sample)
                .map(|joints| joints.iter().map(|(joint, values)| RouteJointValues { joint: *joint, values: values.clone() }).collect())
                .unwrap_or_default()
        };
        let requested = as_values(requested);
        let reached = as_values(reached);
        // The budget is looked at before the body is built: past it, no pose pays for a sweep
        // whose pairs cannot be queried anyway.
        let budget_out = queries >= max_queries || deadline.is_some_and(|d| web_time::Instant::now() >= d);
        // One swept body a pose: every part's verdict reads the same cable `shape` reports.
        let mut unbuilt = None;
        let body = if budget_out {
            None
        } else {
            match solved {
                PoseSolved::Leaned { shape, .. } => match shape.arcs(SWEEP_ARC_TURN) {
                    Some(segs) => match solidcraft_doc::swept_cable_body(od / 2.0, &segs) {
                        Ok(body) => Some(body),
                        Err(e) => {
                            unbuilt = Some(format!("the solved cable's body could not be built at this pose: {e}"));
                            None
                        }
                    },
                    None => {
                        unbuilt = Some("the solved cable turns too sharply at this pose to sweep its body along".into());
                        None
                    }
                },
                PoseSolved::Failed(e) => {
                    unbuilt = Some(unbuilt_reason(e));
                    None
                }
                PoseSolved::GuideTooShort { deficit_mm, .. } => {
                    unbuilt = Some(guide_shortfall(*deficit_mm));
                    None
                }
                PoseSolved::Refused(why) => {
                    unbuilt = Some((*why).into());
                    None
                }
            }
        };
        let cable_box = match &body {
            Some(body) => Some(body.exact_bounds().map_err(|e| bad(cmd, e.to_string()))?),
            None => None,
        };
        let mut parts = Vec::with_capacity(targets.len());
        if body.is_none() && unbuilt.is_none() {
            // The budget ran out before this pose: the shape solved, the check did not reach its
            // body. Every part's pair is unchecked, with the reason.
            for target in targets {
                parts.push(RouteSolvedVerdict {
                    part: target.name.clone(),
                    body: target.body_name.clone(),
                    result: RouteOverlap::Unchecked,
                    reason: Some("the check's work or time budget ran out before this pose".into()),
                    volume_mm3: None,
                });
            }
            undecided += targets.len();
        } else if body.is_none() {
            // No body stands: every part's pair at this pose is unchecked, and the reason says why.
            undecided += targets.len();
        }
        for (j, target) in targets.iter().enumerate() {
            let Some(body) = &body else { break };
            let Some(frame) = frames.get(sample).and_then(|poses| poses.get(j)) else {
                parts.push(RouteSolvedVerdict {
                    part: target.name.clone(),
                    body: target.body_name.clone(),
                    result: RouteOverlap::Unchecked,
                    reason: Some("the pose the motion reached was not captured for this part".into()),
                    volume_mm3: None,
                });
                undecided += 1;
                continue;
            };
            // Exact boxes apart: the bodies share nothing at all.
            if cable_box.as_ref().is_some_and(|cable| apart(cable, &super::contact_sweep::world_box(target.exact_box, frame))) {
                parts.push(RouteSolvedVerdict {
                    part: target.name.clone(),
                    body: target.body_name.clone(),
                    result: RouteOverlap::NoOverlap,
                    reason: None,
                    volume_mm3: None,
                });
                decided += 1;
                continue;
            }
            if queries >= max_queries || deadline.is_some_and(|d| web_time::Instant::now() >= d) {
                parts.push(RouteSolvedVerdict {
                    part: target.name.clone(),
                    body: target.body_name.clone(),
                    result: RouteOverlap::Unchecked,
                    reason: Some("the check's work or time budget ran out before this part".into()),
                    volume_mm3: None,
                });
                undecided += 1;
                continue;
            }
            queries += 1;
            let placed = match solidcraft_kernel::transform_matrix(&target.body, *frame) {
                Ok(placed) => placed,
                Err(e) => {
                    parts.push(RouteSolvedVerdict {
                        part: target.name.clone(),
                        body: target.body_name.clone(),
                        result: RouteOverlap::Unchecked,
                        reason: Some(format!("the part's body could not be placed at this pose: {e}")),
                        volume_mm3: None,
                    });
                    undecided += 1;
                    continue;
                }
            };
            let threshold = 1e-9 * body.size().max(placed.size()).max(1.0).det_powi(3);
            match crate::cmd::interference::measure_overlap(
                body,
                &placed,
                solidcraft_kernel::measure_mass,
                |m| crate::cmd::interference::impossible_overlap(m, body, &placed),
                |v| v > threshold,
                true,
                || deadline.is_some_and(|d| web_time::Instant::now() >= d),
            ) {
                crate::cmd::interference::OverlapOutcome::Empty => {
                    parts.push(RouteSolvedVerdict {
                        part: target.name.clone(),
                        body: target.body_name.clone(),
                        result: RouteOverlap::NoOverlap,
                        reason: None,
                        volume_mm3: None,
                    });
                    decided += 1;
                }
                crate::cmd::interference::OverlapOutcome::Measured(m) if m.volume > threshold => {
                    parts.push(RouteSolvedVerdict {
                        part: target.name.clone(),
                        body: target.body_name.clone(),
                        result: RouteOverlap::Overlap,
                        reason: None,
                        volume_mm3: Some(m.volume),
                    });
                    decided += 1;
                }
                // A shared volume under the app's noise floor: real, but too small to count as
                // an overlap — and not a certified separation either. The pair is left
                // undecided, with what was measured.
                crate::cmd::interference::OverlapOutcome::Measured(m) => {
                    parts.push(RouteSolvedVerdict {
                        part: target.name.clone(),
                        body: target.body_name.clone(),
                        result: RouteOverlap::Uncertain,
                        reason: Some(format!(
                            "the bodies share {:.1e} mm³, under the app's noise floor for their size: too small to count as an overlap, and not a certified separation",
                            m.volume
                        )),
                        volume_mm3: Some(m.volume),
                    });
                    undecided += 1;
                }
                crate::cmd::interference::OverlapOutcome::Unchecked { reason, .. } => {
                    parts.push(RouteSolvedVerdict {
                        part: target.name.clone(),
                        body: target.body_name.clone(),
                        result: RouteOverlap::Uncertain,
                        reason: Some(reason),
                        volume_mm3: None,
                    });
                    undecided += 1;
                }
            }
        }
        samples.push(RouteSolvedSample { sample, requested, reached, unbuilt, parts });
    }
    Ok(RouteSolvedInterference { samples, decided, undecided })
}

fn world_point(t: &Session, path: &[u64], local: Vec3, cmd: &str) -> Result<Vec3> {
    let point = solidcraft_doc::apply_point(&super::path_world(t, path, cmd)?, local);
    point.is_finite().then_some(point).ok_or_else(|| bad(cmd, "an anchor's world point is not finite"))
}

/// A flat cable's face may lean this far from a corner's bend plane, degrees, before the bend is
/// called edgewise: a ribbon takes that much by flexing, not creasing.
const EDGEWISE_DEG: f64 = 1.0;

/// How a flat cable lies along its route at every pose sampled: each rounded corner's bend at the
/// pose it leans most from a flat one, each twist at the pose it is fastest, and the poses where
/// it could not be laid.
fn ribbon_reply(section: RouteSection, sampled: &[Vec<Vec3>], normals: &[Vec<Option<Vec3>>], corners: &[(usize, f64)]) -> RouteRibbon {
    let RouteSection::Ribbon { width, thickness } = section;
    let mut bends: Vec<RouteRibbonBend> = Vec::new();
    let mut twists: Vec<RouteRibbonTwist> = Vec::new();
    let mut unlaid = Vec::new();
    for (sample, (pose, normals)) in sampled.iter().zip(normals).enumerate() {
        let laid = match solidcraft_feature_route::laid_ribbon(pose, corners, normals) {
            Ok(laid) => laid,
            Err(e) => {
                let reason = match e {
                    RibbonLaidError::Laid(LaidError::Sharp { corner }) => format!("the route turns at anchor {corner} without rounding it"),
                    RibbonLaidError::Laid(_) => "the route's rounded corners do not fit on its spans".to_string(),
                    RibbonLaidError::Unheld => "nothing holds the ribbon's face: give an anchor its `normal`, or round a corner".to_string(),
                    RibbonLaidError::AlongPath { anchor } => format!("anchor {anchor}'s `normal` runs along the route"),
                    RibbonLaidError::Conflicting { anchor } => {
                        format!("anchor {anchor}'s `normal` holds the face another way than the anchor at the same place before it")
                    }
                };
                unlaid.push(RouteRibbonUnlaid { sample, reason });
                continue;
            }
        };
        for bend in &laid.lay.bends {
            let Some(&(_, anchor)) = laid.arcs.iter().find(|&&(span, _)| span == bend.span) else { continue };
            let edgewise_deg = bend.edgewise.to_degrees();
            let at = RouteRibbonBend {
                anchor,
                radius_mm: bend.radius,
                edgewise_deg,
                edgewise: edgewise_deg > EDGEWISE_DEG,
                folds: bend.radius < thickness / 2.0,
                at_sample: sample,
            };
            match bends.iter_mut().find(|b| b.anchor == anchor) {
                Some(worst) if worst.edgewise_deg >= edgewise_deg => {}
                Some(worst) => *worst = at,
                None => bends.push(at),
            }
        }
        for twist in &laid.lay.twists {
            let (Some(&from_anchor), Some(&to_anchor)) = (laid.holds.get(twist.from), laid.holds.get(twist.to)) else { continue };
            let twist_deg = twist.angle.to_degrees();
            let deg_per_mm = if twist.length > 0.0 { twist_deg.abs() / twist.length } else { 0.0 };
            let at = RouteRibbonTwist { from_anchor, to_anchor, twist_deg, length_mm: twist.length, deg_per_mm, at_sample: sample };
            match twists.iter_mut().find(|t| t.from_anchor == from_anchor && t.to_anchor == to_anchor) {
                Some(worst) if worst.deg_per_mm >= deg_per_mm => {}
                Some(worst) => *worst = at,
                None => twists.push(at),
            }
        }
    }
    bends.sort_by_key(|b| b.anchor);
    RouteRibbon {
        width_mm: width,
        thickness_mm: thickness,
        edgewise: bends.iter().any(|b| b.edgewise),
        max_deg_per_mm: (unlaid.len() < sampled.len()).then(|| twists.iter().map(|t| t.deg_per_mm).fold(0.0, f64::max)),
        bends,
        twists,
        unlaid,
    }
}

/// The reply's `rounded` block: the feature crate's per-pose outcomes in the schema's words,
/// and the length envelope over the poses where the arcs fit. Where the arcs fit but a rounded
/// corner is one of `folding` (its turn folds the cable: tighter than half its outside diameter,
/// `half_od`, #32658), the pose is `folds`, not `fits`, and has no length.
fn rounded_reply(samples: Vec<RoundedSample>, corners: &[(usize, f64)], folding: &[usize], half_od: Option<f64>) -> Result<RouteRounded> {
    let folds = corners.iter().find(|(anchor, _)| folding.contains(anchor)).copied().zip(half_od);
    let mut out = Vec::with_capacity(samples.len());
    let mut lengths = Vec::with_capacity(samples.len());
    for sample in samples {
        let at = sample.sample;
        match sample.outcome {
            RoundedOutcome::Fits(_) if let Some(((corner, radius_mm), half)) = folds => {
                out.push(RouteRoundedSample::Folds { sample: at, corner, radius_mm, min_radius_mm: half });
            }
            RoundedOutcome::Fits(length_mm) => {
                lengths.push(length_mm);
                out.push(RouteRoundedSample::Fits { sample: at, length_mm });
            }
            RoundedOutcome::Short { span, deficit_mm } => {
                out.push(RouteRoundedSample::ShortSpan { sample: at, span, deficit_mm });
            }
            RoundedOutcome::Unrounded { corner, reason } => {
                out.push(RouteRoundedSample::UnroundedCorner {
                    sample: at,
                    corner,
                    reason: match reason {
                        Unrounded::FoldBack => RouteUnrounded::FoldBack,
                        Unrounded::Coincident => RouteUnrounded::Coincident,
                    },
                });
            }
            RoundedOutcome::UnresolvedSpan { span, within_mm } => {
                out.push(RouteRoundedSample::UnresolvedSpan { sample: at, span, within_mm });
            }
            RoundedOutcome::UnresolvedCorner { corner, reason } => {
                out.push(RouteRoundedSample::UnresolvedCorner {
                    sample: at,
                    corner,
                    reason: match reason {
                        Unresolved::Reversal => RouteUnresolved::Reversal,
                        Unresolved::Coincident => RouteUnresolved::Coincident,
                    },
                });
            }
        }
    }
    // The envelope only when every reached pose fits: a pose the arcs do not fit, or the
    // numbers cannot settle, has no length to take an envelope over.
    let length = (out.len() == lengths.len()).then(|| {
        let (min, max) = lengths.iter().copied().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
        RouteLength { min_mm: min, max_mm: max, swing_mm: max - min }
    });
    Ok(RouteRounded { corners: corners.iter().map(|&(anchor, _)| anchor).collect(), samples: out, length })
}
