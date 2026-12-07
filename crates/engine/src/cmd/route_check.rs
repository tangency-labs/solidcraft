//! `route.check`: what a motion asks of a cable, hose or wire route, on a copy (the design is
//! not changed). The route is its anchors, points on parts as Motion Trace's; the motion is
//! walked once, as a trace walks it, and every anchor is read at each pose: the length between
//! the anchors at every pose (the cut length a cable must cover, and the swing, which is what
//! every cycle flexes it by), the turn at each anchor the route bends through, with the bend's
//! arc length and reach at the radius the anchor allows, the slack loop a fixed cut length
//! leaves, and the tube around the route's clearance to chosen parts (part of #24253). The
//! corners marked `round` are judged instead of passed through: whether their tangent arcs
//! fit on the spans at each pose, and the centreline length with them rounded (part of #3719).

use serde_json::{Value, json};
use solidcraft_doc::routes::{CableRoute, RouteAnchor};
use solidcraft_feature_route::shape::{Hold, Shape, ShapeAnchor, ShapeError, ShapeOptions, shape};
use solidcraft_feature_route::{RoundedOutcome, RoundedSample, Unresolved, Unrounded, measure, rounded, tube, tube_chord_error};
use solidcraft_geom::mesh_distance::TriangleSet;

use crate::params::bad;
use crate::schema::motion_play::{ContactStop, LoopStop};
use crate::schema::route_check::{
    MAX_ANCHORS, RouteAnchorParam, RouteBend, RouteCheckParams, RouteChecked, RouteClearance, RouteLength, RoutePose, RouteRounded,
    RouteRoundedSample, RouteSelfContact, RouteShape, RouteShapeSample, RouteSlackLoop, RouteTurn, RouteUnresolved, RouteUnrounded,
};
use crate::{Result, Session, Vec3};

pub(crate) const DOC: &str = "route: a saved route, by id or name — or anchors: [{occurrence: id|name or occurrence path, point: [x,y,z] world point on it, radius?: mm, round?: true: the \
     cable may round past this corner at its radius, instead of passing through it (only a corner between two spans, and it needs a radius: the \
     anchor's own or the call's)}…] (2…64, in order along the route) — one of the two, not both; radius?: the bend radius every anchor \
     without its own allows (mm, above 0); saved rounded corners keep their own radii; od?: the cable's outside diameter (mm, above 0), \
     only with against: [parts] the tube around the route is checked against. With `against`, a saved route's own diameter stands in \
     when `od` is left out (the parts the anchors sit \
     on usually stay out: the cable passes through their glands); cut_length?: the length the cable is cut to (mm, above 0): the \
     spare length at every pose, and the deepest slack loop a span forms with it; budget_s?: seconds the clearance check runs for \
     (above 0, at most 86400; past it it stops with what it found); study: id|name, or joint: id|name with from and to (degrees for \
     angles, mm for distances, or expressions) and index? (which value, default 0); samples? (2…500, default the study's steps + 1, \
     or 100) → anchors, samples, lengths_mm, length {min_mm, max_mm, swing_mm}, worst {sample, length_mm}, shortest {sample, \
     length_mm}, turns [{anchor, max_deg, at_sample, radius_mm?, arc_mm?, bulge_mm?}], stopped_at, stopped_by_loop, \
     stopped_by_contact, excess_mm?, slack_loop? {span, at_sample, depth_mm}?, rounded? {corners: [the anchors marked `round`], \
     samples: [{result: fits, sample, length_mm: the centreline with the corners rounded, at their radii} | {result: short_span, sample, span, \
     deficit_mm} | {result: unrounded_corner, sample, corner, reason: fold_back|coincident} | {result: unresolved_span, sample, span, within_mm: \
     the span's straight is within this of what the arcs need} | {result: unresolved_corner, sample, corner, reason: reversal|coincident}] (each pose the motion \
     reached; an arc takes its straight off each span it joins, and a span between two rounded corners holds both), length? {min_mm, max_mm, \
     swing_mm} (only when every reached pose fits)}, clearance? {min_mm, at_sample, part, at, \
     stopped_at?} (sampled surface gap only, not a collision certificate), shape? (with lengths: the call's `lengths` for \
     `anchors` — one a span in mm, with each anchor's direction? and slides? as `route.create` takes them — or a saved route's own: \
     the curve of least bending through the anchors that holds the lengths, solved at every pose from the one before) \
     {samples: [{result: solved, sample, tightest_mm} | {result: too_short, sample, first, last, deficit_mm} | {result: unsettled, \
     sample, residual_mm}], tightest: {sample, span, radius_mm, at}, poses_below_radius? (with `radius`), self_contact? (with an \
     od: {sample, distance_mm, at} or null)} (the design is not changed)";

/// The sides of the tube's cross-section polygon; its chord comes off every clearance gap.
const TUBE_SIDES: usize = 16;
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
        if anchors.iter().any(|a| a.occurrence.is_none() || a.point.is_none()) {
            return Err(bad(cmd, "each anchor needs `occurrence` and `point`"));
        }
        Self::resolve(anchors.iter().map(|a| (a.radius, a.round)), default_radius, None, cmd)
    }

    pub(super) fn saved(anchors: &[RouteAnchor], default_radius: Option<f64>, name: &str, cmd: &str) -> Result<Self> {
        anchor_count(anchors.len(), Some(name), cmd)?;
        Self::resolve(anchors.iter().map(|a| (a.radius, a.round)), default_radius, Some(name), cmd)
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

pub(super) fn check(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "route.check";
    let params: RouteCheckParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let default_radius = radius(params.radius, cmd, "`radius`")?;
    // The route to check: its anchors given here, or a saved route by id or name — not both,
    // and not neither. A saved route's anchors are already resolved to the parts they sit
    // on; ad-hoc ones are resolved below.
    let (saved, anchors, Bends { radii, corners }) = match (params.anchors, params.route) {
        (Some(anchors), None) => {
            let bends = Bends::given(&anchors, default_radius, cmd)?;
            (None, anchors, bends)
        }
        (None, Some(key)) => {
            let saved = super::routes::saved_route(s, &key, cmd)?;
            let bends = Bends::saved(&saved.anchors, default_radius, &saved.name, cmd)?;
            (Some(saved), Vec::new(), bends)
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
        Some(route) => route.anchors.iter().map(|a| (a.round, a.slides)).collect(),
        None => anchors.iter().map(|a| (a.round, a.slides)).collect(),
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
    let saved_points = |t: &Session, route: &CableRoute| {
        route.anchors.iter().enumerate().map(|(i, anchor)| super::routes::saved_anchor_at(t, route, i, anchor, cmd)).collect::<Result<Vec<_>>>()
    };
    if let Some(route) = saved {
        // Verify path and identity before sampling as well as on keyed poses; the first key
        // must not hide a broken anchor in the design the caller selected.
        for (i, anchor) in route.anchors.iter().enumerate() {
            super::routes::saved_anchor_at(&t, route, i, anchor, cmd)?;
        }
    }

    let model_keys = params.motion.study.is_some()
        && params.motion.joint.is_none()
        && s.doc.assembly.studies.get(super::study_index(s, p, cmd)?).is_some_and(|m| m.has_model_keys());
    // Only `against` asks for clearance. Saved OD is a fallback for that check, not a request
    // on its own. An explicitly supplied OD still needs targets as it does for an ad-hoc route.
    let clearance = match p.get("against") {
        Some(raw) => {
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
        None if explicit_od.is_some() => {
            return Err(bad(cmd, "give `od` and `against` together: the tube's size, and the parts it is checked against"));
        }
        None => None,
    };

    // Every anchor's point, as Motion Trace reads it; the motion is then walked once, as a trace
    // walks it, and every anchor read at each pose. One walk, not one per anchor: 64 anchors
    // over 500 samples solve the joints 500 times, not 32,000, and the samples line up by
    // construction, stopping together where the motion stops short.
    let mut anchored = Vec::with_capacity(anchors.len());
    for anchor in &anchors {
        let call = json!({
            "occurrence": anchor.occurrence.clone().unwrap_or(Value::Null),
            "point": anchor.point.clone().unwrap_or(Value::Null),
        });
        anchored.push(super::traced_point(s, &call, cmd)?);
    }
    // Each anchor's path and its direction in the part's own frame, where the shape reads them.
    let directed: Vec<(Vec<u64>, Option<Vec3>)> = match (saved, lengths.is_some()) {
        (_, false) => Vec::new(),
        (Some(route), true) => route.anchors.iter().map(|a| (a.occurrence.clone(), a.direction)).collect(),
        (None, true) => {
            let mut placed = s.scratch();
            placed.clear_pending_moves();
            anchors
                .iter()
                .zip(&anchored)
                .map(|(anchor, (path, _))| {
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
    let count = saved.map_or(anchored.len(), |route| route.anchors.len());
    let (default, given, mut plan) = super::motion_plan(s, p, cmd)?;
    let n = super::sample_count(p, default.min(super::MAX_TRACE), super::MAX_TRACE, cmd)?;
    let mut sampled = Vec::with_capacity(n);
    let mut stop = (None, Value::Null, Value::Null);
    let mut clearance_best: Option<(usize, String, [f64; 3], f64)> = None;
    let mut clearance_work = 0usize;
    let mut clearance_stop: Option<usize> = None;
    for k in 0..n {
        let want = plan(&mut t, k, n)?;
        let (r, _) = super::drive_with_contact(&mut t, &want, &given)?;
        let at = match saved {
            Some(route) if model_keys => saved_points(&t, route)?,
            Some(route) => route.anchors.iter().map(|a| world_point(&t, &a.occurrence, a.point, cmd)).collect::<Result<Vec<_>>>()?,
            None => anchored.iter().map(|(path, local)| world_point(&t, path, *local, cmd)).collect::<Result<Vec<_>>>()?,
        };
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
    let turns = measured
        .turns
        .into_iter()
        .map(|turn| RouteTurn {
            anchor: turn.anchor,
            max_deg: turn.max_deg,
            at_sample: turn.at_sample,
            radius_mm: turn.radius_mm,
            arc_mm: turn.arc_mm,
            bulge_mm: turn.bulge_mm,
        })
        .collect();

    super::typed_reply(
        cmd,
        RouteChecked {
            anchors: count,
            samples: sampled.len(),
            lengths_mm: measured.lengths_mm,
            length: RouteLength { min_mm: measured.min_mm, max_mm: measured.max_mm, swing_mm: measured.swing_mm },
            worst: RoutePose { sample: measured.longest_sample, length_mm: measured.max_mm },
            shortest: RoutePose { sample: measured.shortest_sample, length_mm: measured.min_mm },
            turns,
            stopped_at,
            stopped_by_loop,
            stopped_by_contact,
            excess_mm: measured.excess_mm,
            slack_loop: measured.slack_loop.map(|slack| RouteSlackLoop { span: slack.span, at_sample: slack.at_sample, depth_mm: slack.depth_mm }),
            rounded: (!corners.is_empty())
                .then(|| {
                    let samples = rounded(&sampled, &corners).ok_or_else(|| bad(cmd, "the motion took no samples"))?;
                    rounded_reply(samples, &corners)
                })
                .transpose()?,
            clearance: clearance.is_some().then(|| RouteClearance {
                min_mm: clearance_best.as_ref().map(|&(_, _, _, gap)| gap),
                at_sample: clearance_best.as_ref().map(|&(sample, _, _, _)| sample),
                part: clearance_best.as_ref().map(|(_, part, _, _)| part.clone()),
                at: clearance_best.as_ref().map(|&(_, _, at, _)| at),
                stopped_at: clearance_stop,
            }),
            shape: lengths
                .as_ref()
                .map(|lengths| shapes(&sampled, &sampled_directions, &flags, lengths, default_radius, explicit_od.or(saved.and_then(|r| r.od)), cmd))
                .transpose()?,
            param_warnings: Vec::new(),
        },
    )
}

/// The cable's shape at every sampled pose, each solved from the one before, and what its
/// bends come to over the motion.
fn shapes(
    sampled: &[Vec<Vec3>],
    directions: &[Vec<Option<Vec3>>],
    flags: &[(bool, bool)],
    lengths: &[f64],
    radius: Option<f64>,
    od: Option<f64>,
    cmd: &str,
) -> Result<RouteShape> {
    let world = |v: Vec3| [v.x, v.y, v.z];
    let mut seed: Option<Shape> = None;
    let mut samples = Vec::with_capacity(sampled.len());
    let mut tightest: Option<RouteBend> = None;
    let mut below = 0;
    let mut contact: Option<RouteSelfContact> = None;
    for (sample, (points, dirs)) in sampled.iter().zip(directions).enumerate() {
        let anchors: Vec<ShapeAnchor> = points
            .iter()
            .zip(dirs)
            .zip(flags)
            .map(|((&point, &direction), &(_, slides))| ShapeAnchor { point, hold: if slides { Hold::Sliding } else { Hold::Tied }, direction })
            .collect();
        match shape(&anchors, lengths, seed.as_ref(), ShapeOptions::default()) {
            Ok(solved) => {
                let bend = solved.tightest();
                if let Some(bend) = &bend {
                    if radius.is_some_and(|r| bend.radius_mm < r) {
                        below += 1;
                    }
                    if tightest.as_ref().is_none_or(|t| bend.radius_mm < t.radius_mm) {
                        tightest = Some(RouteBend { sample, span: bend.span, radius_mm: bend.radius_mm, at: world(bend.at) });
                    }
                }
                if let Some(touch) = od.and_then(|od| solved.closest_contact(od))
                    && contact.as_ref().is_none_or(|c| touch.distance_mm < c.distance_mm)
                {
                    contact = Some(RouteSelfContact { sample, distance_mm: touch.distance_mm, at: world(touch.at) });
                }
                samples.push(RouteShapeSample::Solved { sample, tightest_mm: bend.map(|b| b.radius_mm) });
                seed = Some(solved);
            }
            Err(ShapeError::TooShort { first, last, deficit_mm }) => samples.push(RouteShapeSample::TooShort { sample, first, last, deficit_mm }),
            Err(ShapeError::Unsettled { residual_mm, .. }) => samples.push(RouteShapeSample::Unsettled { sample, residual_mm }),
            Err(ShapeError::Straightened { span, anchor }) => samples.push(RouteShapeSample::Straightened { sample, span, anchor }),
            Err(ShapeError::Invalid(why)) => return Err(bad(cmd, why)),
        }
    }
    Ok(RouteShape { samples, tightest, poses_below_radius: radius.map(|_| below), self_contact: od.map(|_| contact) })
}

fn world_point(t: &Session, path: &[u64], local: Vec3, cmd: &str) -> Result<Vec3> {
    let point = solidcraft_doc::apply_point(&super::path_world(t, path, cmd)?, local);
    point.is_finite().then_some(point).ok_or_else(|| bad(cmd, "an anchor's world point is not finite"))
}

/// The reply's `rounded` block: the feature crate's per-pose outcomes in the schema's words,
/// and the length envelope over the poses where the arcs fit.
fn rounded_reply(samples: Vec<RoundedSample>, corners: &[(usize, f64)]) -> Result<RouteRounded> {
    let mut out = Vec::with_capacity(samples.len());
    let mut lengths = Vec::with_capacity(samples.len());
    for sample in samples {
        let at = sample.sample;
        match sample.outcome {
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
