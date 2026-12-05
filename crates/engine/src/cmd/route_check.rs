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
use solidcraft_feature_route::{RoundedOutcome, RoundedSample, Unresolved, Unrounded, measure, rounded, tube, tube_chord_error};
use solidcraft_geom::mesh_distance::TriangleSet;

use crate::params::bad;
use crate::schema::motion_play::{ContactStop, LoopStop};
use crate::schema::route_check::{
    MAX_ANCHORS, RouteAnchorParam, RouteCheckParams, RouteChecked, RouteClearance, RouteLength, RoutePose, RouteRounded, RouteRoundedSample,
    RouteSlackLoop, RouteTurn, RouteUnresolved, RouteUnrounded,
};
use crate::{Result, Session};

pub(crate) const DOC: &str = "route: a saved route, by id or name — or anchors: [{occurrence: id|name or occurrence path, point: [x,y,z] world point on it, radius?: mm, round?: true: the \
     cable may round past this corner at its radius, instead of passing through it (only a corner between two spans, and it needs a radius: the \
     anchor's own or the route's)}…] (2…64, in order along the route) — one of the two, not both; a saved route's own outside diameter stands in \
     when `od` is left out; radius?: the bend radius every anchor without its own allows (mm, above 0); od?: the cable's \
     outside diameter (mm, above 0), with against: [parts] the tube around the route is checked against (the parts the anchors sit \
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
     stopped_at?} (sampled surface gap only, not a collision certificate; the design is not changed)";

/// The sides of the tube's cross-section polygon; its chord comes off every clearance gap.
const TUBE_SIDES: usize = 16;
/// Vertices the clearance check places over the whole motion, the tube's and the checked
/// parts', before it stops with what it found: a work budget, as a contact sweep's.
const MAX_PLACED: usize = 500_000_000;

/// A bend radius, in mm: above 0, finite and smaller than 1e7, or the message. `None` stays
/// `None`.
pub(super) fn radius(r: Option<f64>, cmd: &str, what: &str) -> Result<Option<f64>> {
    match r {
        None => Ok(None),
        Some(r) if r.is_finite() && r > 0.0 && r < 1e7 => Ok(Some(r)),
        Some(_) => Err(bad(cmd, format!("{what} must be above 0, in mm (smaller than 1e7)"))),
    }
}

/// The anchors every route command takes: 2…`MAX_ANCHORS`, each with its occurrence and
/// point, each radius above 0, and the corners `round` marks only between two spans and only
/// with a radius — their own or the route's. Returns the resolved radius of every anchor and
/// the rounded corners. `route.check` and the saved-route commands refuse the same inputs
/// with the same words.
pub(super) fn anchors_and_corners(
    anchors: &[RouteAnchorParam],
    default_radius: Option<f64>,
    cmd: &str,
) -> Result<(Vec<Option<f64>>, Vec<(usize, f64)>)> {
    if anchors.len() < 2 || anchors.len() > MAX_ANCHORS {
        return Err(bad(cmd, format!("`anchors` lists 2…{MAX_ANCHORS} anchors along the route")));
    }
    for anchor in anchors {
        if anchor.occurrence.is_none() || anchor.point.is_none() {
            return Err(bad(cmd, "each anchor needs `occurrence` and `point`"));
        }
    }
    let radii = anchors.iter().map(|a| radius(a.radius, cmd, "an anchor's `radius`").map(|r| r.or(default_radius))).collect::<Result<Vec<_>>>()?;
    let mut corners: Vec<(usize, f64)> = Vec::new();
    for (i, anchor) in anchors.iter().enumerate() {
        if !anchor.round {
            continue;
        }
        if i == 0 || i + 1 == anchors.len() {
            return Err(bad(cmd, format!("anchor {i} is an end of the route: `round` marks a corner between two spans")));
        }
        let Some(r) = radii.get(i).copied().flatten() else {
            return Err(bad(cmd, format!("anchor {i} is marked `round` with no bend radius: give `radius` for the anchor or for the route")));
        };
        corners.push((i, r));
    }
    Ok((radii, corners))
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
    let (saved, anchors, radii, corners) = match (params.anchors, params.route) {
        (Some(anchors), None) => {
            let (radii, corners) = anchors_and_corners(&anchors, default_radius, cmd)?;
            (None, anchors, radii, corners)
        }
        (None, Some(key)) => {
            let saved = super::routes::saved_route(s, &key, cmd)?;
            let (radii, corners) = super::routes::saved_rounding(&saved, default_radius, cmd)?;
            (Some(saved), Vec::new(), radii, corners)
        }
        (None, None) => return Err(bad(cmd, "give `anchors`, or a saved `route` by id or name")),
        (Some(_), Some(_)) => return Err(bad(cmd, "give `anchors`, or a saved `route`, not both")),
    };
    // A saved route's own outside diameter stands in when the call gives none.
    let od = radius(params.od.or(saved.as_ref().and_then(|route| route.od)), cmd, "`od`")?;
    let cut_length = radius(params.cut_length, cmd, "`cut_length`")?;
    let budget_s = match params.budget_s {
        None => None,
        Some(v) if v > 0.0 && v <= super::analysis::MAX_BUDGET_S => Some(v),
        Some(_) => return Err(bad(cmd, format!("`budget_s` must be a number of seconds above 0, at most {}", super::analysis::MAX_BUDGET_S))),
    };

    // With `od`, the tube around the route is checked against the chosen parts at every pose.
    let clearance = match (od, p.get("against")) {
        (None, None) => None,
        (Some(od), Some(raw)) => {
            // A study that keys configuration switches or parameter overrides rebuilds parts as
            // it plays: the anchors ride placements and stay right, but the checked meshes would
            // be the ones from before the rebuild.
            if p.get("study").is_some() && s.doc.assembly.studies.get(super::study_index(s, p, cmd)?).is_some_and(|m| m.has_model_keys()) {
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
        _ => return Err(bad(cmd, "give `od` and `against` together: the tube's size, and the parts it is checked against")),
    };

    // Every anchor's point, as Motion Trace reads it; the motion is then walked once, as a trace
    // walks it, and every anchor read at each pose. One walk, not one per anchor: 64 anchors
    // over 500 samples solve the joints 500 times, not 32,000, and the samples line up by
    // construction, stopping together where the motion stops short.
    let mut anchored = Vec::with_capacity(anchors.len());
    if let Some(route) = &saved {
        // A saved route's anchors are already the parts' own points, resolved and guarded
        // where the route was loaded.
        anchored.extend(route.anchors.iter().map(|anchor| (anchor.occurrence.clone(), anchor.point)));
    } else {
        for anchor in &anchors {
            let call = json!({
                "occurrence": anchor.occurrence.clone().unwrap_or(Value::Null),
                "point": anchor.point.clone().unwrap_or(Value::Null),
            });
            anchored.push(super::traced_point(s, &call, cmd)?);
        }
    }
    let mut t = s.scratch();
    // Checked from where the parts are placed: moves only shown (an exploded view, a move not
    // captured yet) are not where the joints are solved.
    t.clear_pending_moves();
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
        let mut at = Vec::with_capacity(anchored.len());
        for (path, local) in anchored.iter() {
            at.push(solidcraft_doc::apply_point(&super::path_world(&t, path, cmd)?, *local));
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
            anchors: anchored.len(),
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
            param_warnings: Vec::new(),
        },
    )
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
